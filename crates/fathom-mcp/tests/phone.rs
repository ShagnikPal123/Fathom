//! Phone page: pairing, auth, CSRF header, lockout, one-time code.
use std::sync::Arc;

use axum::{
    body::Body,
    http::{Request, StatusCode, header},
};
use fathom_mcp::{MockBackend, phone};
use http_body_util::BodyExt;
use tower::ServiceExt;

fn req(
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    x: bool,
    body: Option<&str>,
) -> Request<Body> {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, c);
    }
    if x {
        b = b.header("x-fathom", "1");
    }
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    b.body(Body::from(body.unwrap_or("").to_string())).unwrap()
}

async fn pair(app: &axum::Router, code: &str) -> (StatusCode, Option<String>) {
    let r = app
        .clone()
        .oneshot(req(
            "POST",
            "/api/pair",
            None,
            true,
            Some(&format!(r#"{{"code":"{code}"}}"#)),
        ))
        .await
        .unwrap();
    let c = r
        .headers()
        .get(header::SET_COOKIE)
        .map(|v| v.to_str().unwrap().split(';').next().unwrap().to_string());
    (r.status(), c)
}

#[tokio::test]
async fn full_flow() {
    let backend = Arc::new(MockBackend::default());
    let p = phone::Phone::new(backend.clone());
    let app = phone::router(p.clone());

    // page is public, api is not
    assert_eq!(
        app.clone()
            .oneshot(req("GET", "/", None, false, None))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone()
            .oneshot(req("GET", "/api/status", None, false, None))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        app.clone()
            .oneshot(req(
                "GET",
                "/api/status",
                Some("fathom_token=guess"),
                false,
                None
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );

    let code = p.pairing_code().unwrap();
    assert_eq!(code.len(), 8);
    let (st, cookie) = pair(&app, &code).await;
    assert_eq!(st, StatusCode::OK);
    let cookie = cookie.unwrap();

    // code is one-time
    assert_eq!(pair(&app, &code).await.0, StatusCode::UNAUTHORIZED);
    assert!(p.pairing_code().is_none());

    // authed status works
    let r = app
        .clone()
        .oneshot(req("GET", "/api/status", Some(&cookie), false, None))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);

    // POST without X-Fathom is refused even when paired
    let r = app
        .clone()
        .oneshot(req(
            "POST",
            "/api/task",
            Some(&cookie),
            false,
            Some(r#"{"task":"hi"}"#),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);

    // send task, stop, then task is refused with 409, resume works
    let r = app
        .clone()
        .oneshot(req(
            "POST",
            "/api/task",
            Some(&cookie),
            true,
            Some(r#"{"task":"open Notepad"}"#),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    let body = r.into_body().collect().await.unwrap().to_bytes();
    assert!(String::from_utf8_lossy(&body).contains("running"));
    assert_eq!(
        app.clone()
            .oneshot(req("POST", "/api/stop", Some(&cookie), true, Some("{}")))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        app.clone()
            .oneshot(req(
                "POST",
                "/api/task",
                Some(&cookie),
                true,
                Some(r#"{"task":"x"}"#)
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::CONFLICT
    );
    assert_eq!(
        app.clone()
            .oneshot(req("POST", "/api/resume", Some(&cookie), true, Some("{}")))
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );

    // empty task rejected
    assert_eq!(
        app.clone()
            .oneshot(req(
                "POST",
                "/api/task",
                Some(&cookie),
                true,
                Some(r#"{"task":" "}"#)
            ))
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );

    // bearer works too; revoke kills it
    let tok = cookie.trim_start_matches("fathom_token=").to_string();
    let r = app
        .clone()
        .oneshot(
            Request::builder()
                .uri("/api/status")
                .header(header::AUTHORIZATION, format!("Bearer {tok}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::OK);
    p.revoke_all();
    assert_eq!(
        app.clone()
            .oneshot(req("GET", "/api/status", Some(&cookie), false, None))
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
}

#[tokio::test]
async fn lockout_after_five_wrong_codes() {
    let p = phone::Phone::new(Arc::new(MockBackend::default()));
    let app = phone::router(p.clone());
    let real = p.pairing_code().unwrap();
    let wrong = if real == "00000000" {
        "11111111"
    } else {
        "00000000"
    };
    for _ in 0..4 {
        assert_eq!(pair(&app, wrong).await.0, StatusCode::UNAUTHORIZED);
    }
    assert_eq!(pair(&app, wrong).await.0, StatusCode::TOO_MANY_REQUESTS);
    // even the right code is refused until a new code is made on the PC
    assert_eq!(pair(&app, &real).await.0, StatusCode::TOO_MANY_REQUESTS);
    let fresh = p.new_pairing_code();
    assert_eq!(pair(&app, &fresh).await.0, StatusCode::OK);
}

#[tokio::test]
async fn pair_needs_csrf_header() {
    let p = phone::Phone::new(Arc::new(MockBackend::default()));
    let app = phone::router(p.clone());
    let code = p.pairing_code().unwrap();
    let r = app
        .clone()
        .oneshot(req(
            "POST",
            "/api/pair",
            None,
            false,
            Some(&format!(r#"{{"code":"{code}"}}"#)),
        ))
        .await
        .unwrap();
    assert_eq!(r.status(), StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn real_socket_start_and_stop() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let h = phone::start(
        Arc::new(MockBackend::default()),
        "127.0.0.1:0".parse().unwrap(),
    )
    .await
    .unwrap();
    let mut s = tokio::net::TcpStream::connect(h.addr).await.unwrap();
    s.write_all(b"GET /api/status HTTP/1.0\r\n\r\n")
        .await
        .unwrap();
    let mut out = String::new();
    s.read_to_string(&mut out).await.unwrap();
    assert!(
        out.starts_with("HTTP/1.0 401") || out.starts_with("HTTP/1.1 401"),
        "{out}"
    );
    h.stop();
}
