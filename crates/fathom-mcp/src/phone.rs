//! Phone steering (feature 37): a small LAN web page to send tasks, see status and press Stop.
//!
//! Off by default; the app calls [`start`] only when the user turns it on. Access needs a
//! one-time pairing code shown on the PC. Pairing issues a random 256-bit token (HttpOnly,
//! SameSite=Strict cookie, or `Authorization: Bearer`). State-changing requests also need the
//! `X-Fathom: 1` header so a foreign web page cannot trigger them.
//!
//! Limits, stated plainly: the page is plain HTTP on the local network (no TLS), so anyone who
//! can sniff your LAN could read a token. It is meant for a trusted home network. It never
//! approves risky actions; approval stays on the PC.

use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::oneshot;

use crate::backend::Backend;
use crate::server::MAX_TASK_LEN;

const CODE_TTL: Duration = Duration::from_secs(300);
const MAX_PAIR_FAILURES: u32 = 5;
const MAX_DEVICES: usize = 5;
const PAGE: &str = include_str!("phone.html");

/// Fill `buf` with OS randomness. Failing here means no secure randomness exists, so we stop.
fn random_bytes<const N: usize>() -> [u8; N] {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).expect("OS randomness unavailable");
    b
}

fn new_code() -> String {
    // Rejection sampling avoids modulo bias; 8 digits.
    loop {
        let b = random_bytes::<4>();
        let n = u32::from_le_bytes(b);
        if n < 4_000_000_000 {
            return format!("{:08}", n % 100_000_000);
        }
    }
}

fn new_token() -> String {
    random_bytes::<32>()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Compare without early exit on the first differing byte.
fn ct_eq(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    if a.len() != b.len() {
        return false;
    }
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

struct Auth {
    code: Option<(String, Instant)>,
    failures: u32,
    tokens: Vec<String>,
}

/// Shared state of the phone page.
pub struct Phone {
    backend: Arc<dyn Backend>,
    auth: Mutex<Auth>,
}

impl Phone {
    /// New phone state with a fresh pairing code.
    pub fn new(backend: Arc<dyn Backend>) -> Arc<Self> {
        let p = Arc::new(Self {
            backend,
            auth: Mutex::new(Auth {
                code: None,
                failures: 0,
                tokens: vec![],
            }),
        });
        p.new_pairing_code();
        p
    }

    /// Issue a fresh one-time code (valid 5 minutes) and reset the failure counter.
    pub fn new_pairing_code(&self) -> String {
        let code = new_code();
        let mut a = self.auth.lock().unwrap();
        a.code = Some((code.clone(), Instant::now()));
        a.failures = 0;
        code
    }

    /// The current code, if still valid. Shown on the PC.
    pub fn pairing_code(&self) -> Option<String> {
        let a = self.auth.lock().unwrap();
        a.code
            .as_ref()
            .filter(|(_, t)| t.elapsed() < CODE_TTL)
            .map(|(c, _)| c.clone())
    }

    /// Forget every paired phone.
    pub fn revoke_all(&self) {
        self.auth.lock().unwrap().tokens.clear();
    }

    fn try_pair(&self, given: &str) -> Result<String, PairError> {
        let mut a = self.auth.lock().unwrap();
        if a.failures >= MAX_PAIR_FAILURES {
            return Err(PairError::Locked);
        }
        let ok = match &a.code {
            Some((c, t)) if t.elapsed() < CODE_TTL => ct_eq(c, given.trim()),
            _ => false,
        };
        if !ok {
            a.failures += 1;
            return Err(if a.failures >= MAX_PAIR_FAILURES {
                PairError::Locked
            } else {
                PairError::Wrong
            });
        }
        a.code = None; // one-time
        if a.tokens.len() >= MAX_DEVICES {
            a.tokens.remove(0);
        }
        let t = new_token();
        a.tokens.push(t.clone());
        Ok(t)
    }

    fn token_ok(&self, headers: &HeaderMap) -> bool {
        let mut presented: Vec<String> = vec![];
        if let Some(v) = headers
            .get(header::AUTHORIZATION)
            .and_then(|v| v.to_str().ok())
        {
            if let Some(t) = v.strip_prefix("Bearer ") {
                presented.push(t.trim().to_string());
            }
        }
        if let Some(c) = headers.get(header::COOKIE).and_then(|v| v.to_str().ok()) {
            for part in c.split(';') {
                if let Some(t) = part.trim().strip_prefix("fathom_token=") {
                    presented.push(t.to_string());
                }
            }
        }
        let a = self.auth.lock().unwrap();
        presented
            .iter()
            .any(|p| a.tokens.iter().fold(false, |acc, t| acc | ct_eq(t, p)))
    }
}

enum PairError {
    Wrong,
    Locked,
}

/// The router (also used directly in tests).
pub fn router(phone: Arc<Phone>) -> Router {
    Router::new()
        .route("/", get(|| async { Html(PAGE) }))
        .route("/api/pair", post(pair))
        .route("/api/status", get(status))
        .route("/api/task", post(task))
        .route("/api/stop", post(stop))
        .route("/api/resume", post(resume))
        .with_state(phone)
}

fn err(code: StatusCode, msg: &str) -> Response {
    (code, Json(json!({ "error": msg }))).into_response()
}

fn guard(p: &Phone, h: &HeaderMap, mutating: bool) -> Option<Response> {
    if !p.token_ok(h) {
        return Some(err(StatusCode::UNAUTHORIZED, "not paired"));
    }
    if mutating && h.get("x-fathom").and_then(|v| v.to_str().ok()) != Some("1") {
        return Some(err(StatusCode::FORBIDDEN, "missing X-Fathom header"));
    }
    None
}

#[derive(Deserialize)]
struct PairBody {
    code: String,
}

async fn pair(
    State(p): State<Arc<Phone>>,
    headers: HeaderMap,
    Json(b): Json<PairBody>,
) -> Response {
    if headers.get("x-fathom").and_then(|v| v.to_str().ok()) != Some("1") {
        return err(StatusCode::FORBIDDEN, "missing X-Fathom header");
    }
    match p.try_pair(&b.code) {
        Ok(t) => {
            let mut r = Json(json!({ "ok": true })).into_response();
            let cookie =
                format!("fathom_token={t}; HttpOnly; SameSite=Strict; Path=/; Max-Age=2592000");
            r.headers_mut()
                .insert(header::SET_COOKIE, HeaderValue::from_str(&cookie).unwrap());
            r
        }
        Err(PairError::Wrong) => err(StatusCode::UNAUTHORIZED, "wrong code"),
        Err(PairError::Locked) => err(
            StatusCode::TOO_MANY_REQUESTS,
            "too many wrong codes; make a new code on the PC",
        ),
    }
}

async fn status(State(p): State<Arc<Phone>>, headers: HeaderMap) -> Response {
    if let Some(r) = guard(&p, &headers, false) {
        return r;
    }
    Json(p.backend.status().await).into_response()
}

#[derive(Deserialize)]
struct TaskBody {
    task: String,
}

async fn task(
    State(p): State<Arc<Phone>>,
    headers: HeaderMap,
    Json(b): Json<TaskBody>,
) -> Response {
    if let Some(r) = guard(&p, &headers, true) {
        return r;
    }
    let t = b.task.trim().to_string();
    if t.is_empty() || t.len() > MAX_TASK_LEN {
        return err(StatusCode::BAD_REQUEST, "task empty or too long");
    }
    match p.backend.start_task(t).await {
        Ok(s) => Json(s).into_response(),
        Err(e) => err(StatusCode::CONFLICT, &e.to_string()),
    }
}

async fn stop(State(p): State<Arc<Phone>>, headers: HeaderMap) -> Response {
    if let Some(r) = guard(&p, &headers, true) {
        return r;
    }
    Json(p.backend.stop().await).into_response()
}

async fn resume(State(p): State<Arc<Phone>>, headers: HeaderMap) -> Response {
    if let Some(r) = guard(&p, &headers, true) {
        return r;
    }
    Json(p.backend.resume().await).into_response()
}

/// A running phone server.
pub struct PhoneHandle {
    /// Where it listens.
    pub addr: SocketAddr,
    /// Pairing state: show `phone.pairing_code()` on the PC.
    pub phone: Arc<Phone>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl PhoneHandle {
    /// Turn the page off. Paired tokens are dropped.
    pub fn stop(mut self) {
        self.phone.revoke_all();
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
    }
}

/// Start the phone page on `bind` (for example `0.0.0.0:7878`). Off unless this is called.
pub async fn start(backend: Arc<dyn Backend>, bind: SocketAddr) -> std::io::Result<PhoneHandle> {
    let phone = Phone::new(backend);
    let listener = tokio::net::TcpListener::bind(bind).await?;
    let addr = listener.local_addr()?;
    let (tx, rx) = oneshot::channel();
    let app = router(phone.clone());
    tokio::spawn(async move {
        let _ = axum::serve(listener, app)
            .with_graceful_shutdown(async {
                let _ = rx.await;
            })
            .await;
    });
    Ok(PhoneHandle {
        addr,
        phone,
        shutdown: Some(tx),
    })
}
