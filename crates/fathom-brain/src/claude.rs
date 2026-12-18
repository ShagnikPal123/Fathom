//! Claude through the Anthropic Messages API (plain HTTPS; there is no official Rust SDK).
//!
//! Format checked against the current docs (platform.claude.com/docs/en/api/messages): POST
//! /v1/messages with `x-api-key` and `anthropic-version`, a forced tool call (`tool_choice`
//! type tool) whose `input` is the action, `tool_result` blocks to answer it, and
//! `cache_control` ephemeral breakpoints. To save tokens the conversation keeps the first full
//! outline and later turns send only the diff of what changed. The key comes from
//! ANTHROPIC_API_KEY or the config file and is never logged or printed.

use crate::openai::{agent, http_error};
use fathom_core::{
    HistoryItem, Model, ModelError, StepReply, StepRequest, Usage,
    protocol::{SYSTEM_PROMPT, decision_from_value, describe, user_prompt},
};
use serde_json::{Value, json};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

pub const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
pub const DEFAULT_BASE: &str = "https://api.anthropic.com";
/// Value shown in the current docs' request examples; override with ANTHROPIC_VERSION.
pub const DEFAULT_VERSION: &str = "2026-10-21";
/// Start a fresh conversation after this many steps (keeps the request small).
const MAX_TURNS: u32 = 10;

pub struct Claude {
    pub model: String,
    pub base_url: String,
    pub version: String,
    api_key: String,
    conv: Mutex<Conv>,
}

#[derive(Default)]
struct Conv {
    messages: Vec<Value>,
    /// tool_use id awaiting its tool_result.
    open_tool: Option<String>,
    turns: u32,
}

impl std::fmt::Debug for Claude {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claude")
            .field("model", &self.model)
            .field("api_key", &"<hidden>")
            .finish()
    }
}

/// Anthropic requires an object at the root of a tool's input schema, so the strict
/// per-action `anyOf` becomes one object listing every field; `action` picks the variant.
pub fn tool_input_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "action": {"type": "string", "enum": ["click","double_click","right_click","type","key","scroll","focus_window","open_app","set_value","toggle","select","window","move_window","done","fail"]},
            "element_id": {"type": "integer", "description": "[id] from the outline (click, double_click, right_click, type, scroll, set_value, toggle, select)"},
            "text": {"type": "string", "description": "type: the text to enter"},
            "keys": {"type": "string", "description": "key: chord such as ctrl+s or enter"},
            "direction": {"type": "string", "enum": ["up","down","left","right"], "description": "scroll"},
            "title": {"type": "string", "description": "focus_window / window / move_window: window title text"},
            "name": {"type": "string", "description": "open_app: app name"},
            "value": {"type": "string", "description": "set_value: the new value"},
            "op": {"type": "string", "enum": ["minimize","maximize","restore","close"], "description": "window"},
            "monitor": {"type": "string", "description": "move_window: e.g. 'second screen', '1'"},
            "side": {"type": "string", "enum": ["left","right","full"], "description": "move_window"},
            "summary": {"type": "string", "description": "done: what was accomplished"},
            "reason": {"type": "string", "description": "fail: why it cannot be done"}
        },
        "required": ["action"]
    })
}

impl Claude {
    pub fn new(
        api_key: &str,
        model: Option<&str>,
        base_url: Option<&str>,
        version: Option<&str>,
    ) -> Self {
        Claude {
            model: model.unwrap_or(DEFAULT_MODEL).to_string(),
            base_url: base_url
                .unwrap_or(DEFAULT_BASE)
                .trim_end_matches('/')
                .to_string(),
            version: version.unwrap_or(DEFAULT_VERSION).to_string(),
            api_key: api_key.to_string(),
            conv: Mutex::new(Conv::default()),
        }
    }

    /// Build the request body for the current conversation. Public for tests.
    pub fn body(&self, messages: &[Value], tool_choice: Value, effort_deep: bool) -> Value {
        // One cache breakpoint on the system prompt (+tools before it) and one on the newest
        // user block, so each turn reads the earlier turns from the cache.
        let mut msgs = messages.to_vec();
        if let Some(last) = msgs.last_mut()
            && let Some(blocks) = last["content"].as_array_mut()
            && let Some(b) = blocks.last_mut()
        {
            b["cache_control"] = json!({"type": "ephemeral"});
        }
        json!({
            "model": self.model,
            "max_tokens": if effort_deep { 1024 } else { 300 },
            "system": [{"type": "text", "text": SYSTEM_PROMPT, "cache_control": {"type": "ephemeral"}}],
            "tools": [{
                "name": "act",
                "description": "Perform the single next action on the desktop, or report done / fail.",
                "input_schema": tool_input_schema(),
            }],
            "tool_choice": tool_choice,
            "messages": msgs,
        })
    }

    fn send(&self, body: &Value) -> Result<Value, ModelError> {
        let url = format!("{}/v1/messages", self.base_url);
        let mut resp = agent(Duration::from_secs(90))
            .post(&url)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", &self.version)
            .header("content-type", "application/json")
            .send(body.to_string())
            .map_err(http_error)?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| ModelError::Transport(e.to_string()))?;
        let v: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
        if status == 401 || status == 403 {
            return Err(ModelError::Auth(format!(
                "Anthropic rejected the API key (HTTP {status})"
            )));
        }
        if status >= 400 {
            let m = v["error"]["message"].as_str().unwrap_or("").to_string();
            return Err(ModelError::Transport(format!("HTTP {status}: {m}")));
        }
        Ok(v)
    }

    /// Pull the action out of a response and the usage numbers.
    pub fn parse_response(v: &Value, millis: f64) -> Result<(StepReply, String), ModelError> {
        let blocks = v["content"]
            .as_array()
            .ok_or_else(|| ModelError::BadReply("no content".into()))?;
        let tool = blocks
            .iter()
            .find(|b| b["type"] == "tool_use" && b["name"] == "act")
            .ok_or_else(|| ModelError::BadReply("the model did not call the act tool".into()))?;
        let decision = decision_from_value(&tool["input"]).map_err(ModelError::BadReply)?;
        let u = &v["usage"];
        let cached = u["cache_read_input_tokens"].as_u64().unwrap_or(0);
        let created = u["cache_creation_input_tokens"].as_u64().unwrap_or(0);
        let input = u["input_tokens"].as_u64().unwrap_or(0) + cached + created;
        Ok((
            StepReply {
                decision,
                usage: Usage {
                    input_tokens: input as u32,
                    output_tokens: u["output_tokens"].as_u64().unwrap_or(0) as u32,
                    cached_tokens: cached as u32,
                },
                millis,
                raw: tool["input"].to_string(),
            },
            tool["id"].as_str().unwrap_or("").to_string(),
        ))
    }
}

fn result_text(h: &HistoryItem) -> String {
    format!(
        "{} -> {}{}",
        describe(&h.action),
        h.outcome,
        match h.changed {
            Some(true) => " (screen changed)",
            Some(false) => " (screen did NOT change)",
            None => "",
        }
    )
}

impl Model for Claude {
    fn name(&self) -> String {
        format!("claude:{}", self.model)
    }

    fn reset(&self) {
        *self.conv.lock().unwrap() = Conv::default();
    }

    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError> {
        let t = Instant::now();
        let mut conv = self.conv.lock().unwrap();
        // First turn, or a resumed task, or an over-long conversation: start fresh with
        // the full outline and a summary of what happened.
        let fresh = conv.messages.is_empty()
            || conv.open_tool.is_none() && req.steps_this_run == 0
            || conv.turns >= MAX_TURNS;
        let use_diff = !fresh && req.outline.diff.is_some();
        let text = user_prompt(req, use_diff);
        let mut blocks: Vec<Value> = Vec::new();
        if fresh {
            *conv = Conv::default();
        } else if let (Some(id), Some(last)) = (conv.open_tool.take(), req.history.last()) {
            blocks.push(
                json!({"type": "tool_result", "tool_use_id": id, "content": result_text(last)}),
            );
        }
        blocks.push(json!({"type": "text", "text": text}));
        let sent_len = conv.messages.len();
        conv.messages
            .push(json!({"role": "user", "content": blocks}));
        let choice = json!({"type": "tool", "name": "act"});
        let mut result = self.send(&self.body(&conv.messages, choice, req.effort.thinking()));
        if let Err(ModelError::Transport(m)) = &result
            && m.contains("tool_choice")
        {
            // Some models refuse a forced tool: ask for any tool instead.
            result = self.send(&self.body(
                &conv.messages,
                json!({"type": "any"}),
                req.effort.thinking(),
            ));
        }
        let v = match result {
            Ok(v) => v,
            Err(e) => {
                conv.messages.truncate(sent_len);
                return Err(e);
            }
        };
        let (reply, tool_id) = Self::parse_response(&v, t.elapsed().as_secs_f64() * 1000.0)
            .inspect_err(|_| {
                conv.messages.truncate(sent_len);
            })?;
        conv.messages.push(json!({"role": "assistant", "content": [
            {"type": "tool_use", "id": tool_id, "name": "act", "input": serde_json::from_str::<Value>(&reply.raw).unwrap_or(Value::Null)}
        ]}));
        conv.open_tool = Some(tool_id);
        conv.turns += 1;
        Ok(reply)
    }
}
