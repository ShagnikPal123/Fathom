//! The MCP server: six tools over a [`Backend`].
//!
//! Tool surface (shapes adapted from DeskDive, MIT, see `docs/REFERENCES-mcp.md` (to merge into REFERENCES.md)):
//! `fathom_observe`, `fathom_act`, `fathom_task`, `fathom_status`, `fathom_stop`, `fathom_resume`.
//! MCP callers can never approve a risky action: `fathom_act` reports `needs_approval` and the
//! person at the PC decides in Fathom's own UI.

use std::sync::Arc;

use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::Value;

use crate::backend::{ActOutcome, ActRequest, Backend, BackendError, ObserveRequest, Status};

/// Longest task text accepted, in bytes.
pub const MAX_TASK_LEN: usize = 4000;
/// Longest serialized action accepted, in bytes.
pub const MAX_ACTION_LEN: usize = 16_000;

/// Arguments of `fathom_act`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ActParams {
    /// `observation_id` from the latest `fathom_observe`. Needed for any action with a `target`.
    pub observation_id: Option<String>,
    /// One action as JSON, for example `{"type":"invoke","target":12}`,
    /// `{"type":"set_value","target":4,"text":"hello"}`, `{"type":"key","chord":"ctrl+s"}`,
    /// `{"type":"type","text":"hi"}`, `{"type":"scroll","target":7,"dx":0,"dy":-300}`.
    pub action: Value,
}

/// Arguments of `fathom_task`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct TaskParams {
    /// What to do, in plain language, for example "open Notepad and type hello".
    pub task: String,
}

/// MCP front end for Fathom.
#[derive(Clone)]
pub struct FathomServer {
    backend: Arc<dyn Backend>,
    tool_router: ToolRouter<Self>,
}

fn json_result(v: &impl serde::Serialize) -> CallToolResult {
    CallToolResult::success(vec![ContentBlock::text(
        serde_json::to_string_pretty(v).unwrap_or_default(),
    )])
}

fn tool_error(msg: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(msg.into())])
}

fn backend_error(e: BackendError) -> CallToolResult {
    tool_error(e.to_string())
}

#[tool_router]
impl FathomServer {
    /// Create a server over a backend.
    pub fn new(backend: Arc<dyn Backend>) -> Self {
        Self {
            backend,
            tool_router: Self::tool_router(),
        }
    }

    /// Observe the desktop: UI outline, monitors and an optional screenshot.
    #[tool(
        name = "fathom_observe",
        description = "Look at the desktop. Returns a text outline of the UI (one line per element with a ref id), the monitor layout and, unless screenshot=false, a PNG. Prefer the outline: it is cheaper and exact. Call this before fathom_act and again after the screen changes.",
        annotations(read_only_hint = true)
    )]
    pub async fn fathom_observe(
        &self,
        Parameters(req): Parameters<ObserveRequest>,
    ) -> CallToolResult {
        match self.backend.observe(req).await {
            Err(e) => backend_error(e),
            Ok(obs) => {
                let header = serde_json::json!({
                    "observation_id": obs.observation_id,
                    "monitors": obs.monitors,
                });
                let mut content = vec![ContentBlock::text(format!("{header}\n{}", obs.outline))];
                if let Some(png) = obs.png_base64 {
                    content.push(ContentBlock::image(png, "image/png"));
                }
                CallToolResult::success(content)
            }
        }
    }

    /// Run one action.
    #[tool(
        name = "fathom_act",
        description = "Run ONE action on the desktop using ref ids from the latest fathom_observe. Fathom prefers UI Automation (no cursor movement) and tells you which method ran. Risky actions (send, delete, buy, install, credentials) are NOT executed: you get outcome=needs_approval and the person at the PC must approve in Fathom. Do not retry those; tell the person. outcome=stale means observe again.",
        annotations(destructive_hint = true)
    )]
    pub async fn fathom_act(&self, Parameters(p): Parameters<ActParams>) -> CallToolResult {
        if !p.action.is_object() {
            return tool_error("action must be a JSON object");
        }
        if p.action.to_string().len() > MAX_ACTION_LEN {
            return tool_error("action too large");
        }
        let req = ActRequest {
            observation_id: p.observation_id,
            action: p.action,
        };
        match self.backend.act(req).await {
            Err(e) => backend_error(e),
            Ok(outcome) => {
                let is_ok = matches!(
                    outcome,
                    ActOutcome::Done { .. } | ActOutcome::NeedsApproval { .. }
                );
                let r = json_result(&outcome);
                if is_ok {
                    r
                } else {
                    CallToolResult::error(r.content)
                }
            }
        }
    }

    /// Start a natural-language task and return at once.
    #[tool(
        name = "fathom_task",
        description = "Hand Fathom a whole task in plain language (\"open Calculator and compute 12*7\"). It runs in the background with Fathom's own agent and returns immediately; poll fathom_status. Use fathom_observe/fathom_act instead when you want to drive step by step."
    )]
    pub async fn fathom_task(&self, Parameters(p): Parameters<TaskParams>) -> CallToolResult {
        let task = p.task.trim().to_string();
        if task.is_empty() {
            return tool_error("task is empty");
        }
        if task.len() > MAX_TASK_LEN {
            return tool_error(format!("task longer than {MAX_TASK_LEN} bytes"));
        }
        match self.backend.start_task(task).await {
            Ok(s) => json_result(&s),
            Err(e) => backend_error(e),
        }
    }

    /// Current agent status.
    #[tool(
        name = "fathom_status",
        description = "Read Fathom's state: idle, running, awaiting_approval or stopped, the current task, step count and last step.",
        annotations(read_only_hint = true)
    )]
    pub async fn fathom_status(&self) -> CallToolResult {
        let s: Status = self.backend.status().await;
        json_result(&s)
    }

    /// Stop everything.
    #[tool(
        name = "fathom_stop",
        description = "Stop all automation now and release any held keys or mouse buttons. Always safe to call."
    )]
    pub async fn fathom_stop(&self) -> CallToolResult {
        json_result(&self.backend.stop().await)
    }

    /// Resume after a stop.
    #[tool(
        name = "fathom_resume",
        description = "Clear a stop so Fathom accepts work again. Only call this if the person asked you to continue."
    )]
    pub async fn fathom_resume(&self) -> CallToolResult {
        json_result(&self.backend.resume().await)
    }
}

#[tool_handler(router = self.tool_router)]
impl ServerHandler for FathomServer {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("fathom", env!("CARGO_PKG_VERSION")))
            .with_instructions(
                "Fathom operates this Windows PC in the background. Loop: fathom_observe, then fathom_act with ref ids, then observe again to verify. \
                 Risky actions need the person's approval on the PC; you cannot grant it. fathom_stop halts everything.",
            )
    }
}
