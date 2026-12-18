//! The thin adapter between the MCP/phone front ends and the Fathom agent.
//!
//! `fathom-mcp` never touches OS APIs or the agent loop directly. The app crate implements
//! [`Backend`] on top of `fathom-core` (Platform + agent loop + approval gate) and hands it to
//! [`crate::FathomServer`] and [`crate::phone`]. Until M1-M4 are merged, tests and the
//! `stdio_mock` example use [`MockBackend`].

use std::sync::Mutex;

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Why a backend call failed. Shown to the caller as a tool error.
#[derive(Debug, thiserror::Error)]
pub enum BackendError {
    /// The caller's request was malformed or not allowed.
    #[error("{0}")]
    Invalid(String),
    /// The agent or platform failed.
    #[error("{0}")]
    Failed(String),
}

/// What an observation should include.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ObserveRequest {
    /// Longest screenshot side in pixels. Smaller means fewer tokens. Omit for the backend default.
    pub max_size: Option<u32>,
    /// Include a PNG screenshot next to the UI outline. Default true.
    pub screenshot: Option<bool>,
    /// Limit the observation to one window title (substring match). Omit for the whole desktop.
    pub window: Option<String>,
}

/// One monitor, so callers can reason about multi-monitor desktops.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct MonitorInfo {
    /// Stable index.
    pub index: u32,
    /// True for the primary display.
    pub primary: bool,
    /// Left edge in virtual-desktop pixels.
    pub x: i32,
    /// Top edge in virtual-desktop pixels.
    pub y: i32,
    /// Width in pixels.
    pub width: u32,
    /// Height in pixels.
    pub height: u32,
}

/// Result of an observation.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Observation {
    /// Id to pass back to `fathom_act`. Actions on an older id are rejected as stale.
    pub observation_id: String,
    /// Text outline of the UI tree: one line per element with its `ref` id, role, name, state.
    pub outline: String,
    /// Monitors present when this was taken.
    pub monitors: Vec<MonitorInfo>,
    /// Base64 PNG, if requested and available.
    pub png_base64: Option<String>,
}

/// One action. The JSON shape is the `Action` enum from `fathom-core`
/// (for example `{"type":"invoke","target":12}`); this crate passes it through untouched
/// so it never drifts from the core definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActRequest {
    /// The observation the targets come from. Omit only for actions that use no targets.
    pub observation_id: Option<String>,
    /// The action, in `fathom-core` JSON form.
    pub action: Value,
}

/// How an action ended.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum ActOutcome {
    /// The action ran.
    Done {
        /// Which tier ran it: `uia`, `window_msg` or `send_input`.
        method: String,
        /// Whether the result was verified on screen.
        verified: bool,
        /// Free-form note, for example a fallback warning.
        note: String,
    },
    /// The action is risky and waits for the person at the PC. MCP callers cannot approve it.
    NeedsApproval {
        /// Id of the pending approval.
        approval_id: String,
        /// Risk category, for example `send`, `delete`, `purchase`, `credentials`.
        risk: String,
        /// Human-readable description shown on the PC.
        description: String,
    },
    /// The observation id is out of date. Observe again.
    Stale,
    /// Refused (stopped session, policy, unknown target).
    Rejected {
        /// Why.
        reason: String,
    },
}

/// Coarse agent state.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunState {
    /// Nothing running.
    Idle,
    /// Working on a task.
    Running,
    /// Waiting for the person to approve a risky step.
    AwaitingApproval,
    /// Stopped by the kill switch or a Stop call. Needs `fathom_resume`.
    Stopped,
}

/// Snapshot of the agent.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// Coarse state.
    pub state: RunState,
    /// The task being worked on, if any.
    pub task: Option<String>,
    /// Steps taken on the current task.
    pub steps: u32,
    /// What the last step did, in plain words.
    pub last_step: Option<String>,
    /// Bumps on every state change, so callers can tell when something changed.
    pub revision: u64,
}

/// The agent as seen by the front ends. Implemented by the app crate over `fathom-core`.
#[async_trait]
pub trait Backend: Send + Sync + 'static {
    /// Observe the desktop.
    async fn observe(&self, req: ObserveRequest) -> Result<Observation, BackendError>;
    /// Run one action. Risky actions return [`ActOutcome::NeedsApproval`], never run silently.
    async fn act(&self, req: ActRequest) -> Result<ActOutcome, BackendError>;
    /// Start a natural-language task in the agent loop and return immediately.
    async fn start_task(&self, task: String) -> Result<Status, BackendError>;
    /// Current status.
    async fn status(&self) -> Status;
    /// Stop everything and release held input. Always succeeds.
    async fn stop(&self) -> Status;
    /// Clear a stop so new work is accepted.
    async fn resume(&self) -> Status;
}

/// In-memory backend for tests and the `stdio_mock` example. Records what it was asked to do.
pub struct MockBackend {
    inner: Mutex<MockState>,
}

struct MockState {
    status: Status,
    obs_counter: u64,
    current_obs: Option<String>,
    /// Calls received, newest last, as `"kind:detail"`.
    log: Vec<String>,
}

impl Default for MockBackend {
    fn default() -> Self {
        Self {
            inner: Mutex::new(MockState {
                status: Status {
                    state: RunState::Idle,
                    task: None,
                    steps: 0,
                    last_step: None,
                    revision: 0,
                },
                obs_counter: 0,
                current_obs: None,
                log: vec![],
            }),
        }
    }
}

impl MockBackend {
    /// Calls received so far.
    pub fn log(&self) -> Vec<String> {
        self.inner.lock().unwrap().log.clone()
    }
}

const TINY_PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==";

#[async_trait]
impl Backend for MockBackend {
    async fn observe(&self, req: ObserveRequest) -> Result<Observation, BackendError> {
        let mut s = self.inner.lock().unwrap();
        s.obs_counter += 1;
        let id = format!("obs-{}", s.obs_counter);
        s.current_obs = Some(id.clone());
        s.log.push(format!(
            "observe:{}",
            req.window.clone().unwrap_or_default()
        ));
        Ok(Observation {
            observation_id: id,
            outline:
                "[1] window \"Mock\"\n  [2] button \"OK\" invoke\n  [3] button \"Send\" invoke"
                    .into(),
            monitors: vec![MonitorInfo {
                index: 0,
                primary: true,
                x: 0,
                y: 0,
                width: 1920,
                height: 1080,
            }],
            png_base64: if req.screenshot.unwrap_or(true) {
                Some(TINY_PNG.into())
            } else {
                None
            },
        })
    }

    async fn act(&self, req: ActRequest) -> Result<ActOutcome, BackendError> {
        let mut s = self.inner.lock().unwrap();
        if s.status.state == RunState::Stopped {
            return Ok(ActOutcome::Rejected {
                reason: "session stopped".into(),
            });
        }
        if req.observation_id.is_some() && req.observation_id != s.current_obs {
            return Ok(ActOutcome::Stale);
        }
        s.log.push(format!("act:{}", req.action));
        if req.action.get("target") == Some(&Value::from(3)) {
            s.status.state = RunState::AwaitingApproval;
            s.status.revision += 1;
            return Ok(ActOutcome::NeedsApproval {
                approval_id: "appr-1".into(),
                risk: "send".into(),
                description: "Click \"Send\"".into(),
            });
        }
        s.status.steps += 1;
        Ok(ActOutcome::Done {
            method: "uia".into(),
            verified: true,
            note: String::new(),
        })
    }

    async fn start_task(&self, task: String) -> Result<Status, BackendError> {
        let mut s = self.inner.lock().unwrap();
        if s.status.state == RunState::Stopped {
            return Err(BackendError::Invalid("stopped; call resume first".into()));
        }
        s.log.push(format!("task:{task}"));
        s.status = Status {
            state: RunState::Running,
            task: Some(task),
            steps: 0,
            last_step: None,
            revision: s.status.revision + 1,
        };
        Ok(s.status.clone())
    }

    async fn status(&self) -> Status {
        self.inner.lock().unwrap().status.clone()
    }

    async fn stop(&self) -> Status {
        let mut s = self.inner.lock().unwrap();
        s.log.push("stop".into());
        s.status.state = RunState::Stopped;
        s.status.revision += 1;
        s.status.clone()
    }

    async fn resume(&self) -> Status {
        let mut s = self.inner.lock().unwrap();
        s.log.push("resume".into());
        s.status.state = RunState::Idle;
        s.status.task = None;
        s.status.revision += 1;
        s.status.clone()
    }
}
