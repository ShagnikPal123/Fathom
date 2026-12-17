//! OpenAI-compatible chat endpoint: covers llama-server, Ollama, LM Studio and OpenAI itself.

use fathom_core::{
    Decision, Model, ModelError, StepReply, StepRequest, Usage,
    protocol::{SYSTEM_PROMPT, action_schema, decision_from_value, parse_decision, user_prompt},
};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// Extra request fields some servers understand and strict APIs reject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flavor {
    /// llama-server: `cache_prompt`, `chat_template_kwargs` (thinking off), strict grammar.
    LlamaServer,
    /// Anything else that speaks the same JSON.
    Generic,
}

pub struct OpenAiCompat {
    pub base_url: String,
    pub model: String,
    api_key: Option<String>,
    pub flavor: Flavor,
    pub timeout: Duration,
    label: String,
}

impl std::fmt::Debug for OpenAiCompat {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // Never print the key.
        f.debug_struct("OpenAiCompat")
            .field("base_url", &self.base_url)
            .field("model", &self.model)
            .field("api_key", &self.api_key.as_ref().map(|_| "<set>"))
            .finish()
    }
}

pub(crate) fn http_error(e: ureq::Error) -> ModelError {
    match e {
        ureq::Error::StatusCode(401 | 403) => {
            ModelError::Auth("the server rejected the API key".into())
        }
        ureq::Error::StatusCode(c) => ModelError::Transport(format!("HTTP {c}")),
        other => ModelError::Transport(other.to_string()),
    }
}

pub(crate) fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // Keep the body of 4xx/5xx replies readable for error messages.
        .http_status_as_error(false)
        .build()
        .into()
}

impl OpenAiCompat {
    pub fn new(base_url: &str, model: &str, api_key: Option<String>, flavor: Flavor) -> Self {
        OpenAiCompat {
            base_url: base_url.trim_end_matches('/').to_string(),
            model: model.to_string(),
            api_key: api_key.filter(|k| !k.is_empty()),
            flavor,
            timeout: Duration::from_secs(120),
            label: format!("openai-compatible:{model}"),
        }
    }

    pub fn with_label(mut self, l: &str) -> Self {
        self.label = l.to_string();
        self
    }

    pub fn request_body(&self, req: &StepRequest<'_>) -> Value {
        let mut body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": SYSTEM_PROMPT},
                {"role": "user", "content": user_prompt(req, false)},
            ],
            "temperature": 0,
            "max_tokens": if req.effort.thinking() { 1500 } else { 200 },
            "response_format": {
                "type": "json_schema",
                "json_schema": {"name": "action", "strict": self.flavor == Flavor::LlamaServer, "schema": action_schema()}
            },
        });
        if self.flavor == Flavor::LlamaServer {
            body["cache_prompt"] = json!(true);
            body["chat_template_kwargs"] = json!({"enable_thinking": req.effort.thinking()});
        }
        body
    }

    fn post(&self, body: &Value) -> Result<Value, ModelError> {
        let url = format!("{}/chat/completions", self.base_url);
        let mut r = agent(self.timeout)
            .post(&url)
            .header("content-type", "application/json");
        if let Some(k) = &self.api_key {
            r = r.header("authorization", &format!("Bearer {k}"));
        }
        let mut resp = r.send(body.to_string()).map_err(http_error)?;
        let status = resp.status().as_u16();
        let text = resp
            .body_mut()
            .read_to_string()
            .map_err(|e| ModelError::Transport(e.to_string()))?;
        if status == 401 || status == 403 {
            return Err(ModelError::Auth("the server rejected the API key".into()));
        }
        if status >= 400 {
            let msg: String = text.chars().take(300).collect();
            return Err(ModelError::Transport(format!("HTTP {status}: {msg}")));
        }
        serde_json::from_str(&text).map_err(|e| ModelError::BadReply(format!("not JSON: {e}")))
    }

    pub fn parse_reply(&self, v: &Value, millis: f64) -> Result<StepReply, ModelError> {
        let content = v["choices"][0]["message"]["content"]
            .as_str()
            .ok_or_else(|| ModelError::BadReply("no message content".into()))?;
        let decision = parse_decision(content).map_err(ModelError::BadReply)?;
        let u = &v["usage"];
        let cached = v["timings"]["cache_n"]
            .as_u64()
            .or_else(|| u["prompt_tokens_details"]["cached_tokens"].as_u64())
            .unwrap_or(0);
        Ok(StepReply {
            decision,
            usage: Usage {
                input_tokens: u["prompt_tokens"].as_u64().unwrap_or(0) as u32,
                output_tokens: u["completion_tokens"].as_u64().unwrap_or(0) as u32,
                cached_tokens: cached as u32,
            },
            millis,
            raw: content.to_string(),
        })
    }
}

impl Model for OpenAiCompat {
    fn name(&self) -> String {
        self.label.clone()
    }

    fn step(&self, req: &StepRequest<'_>) -> Result<StepReply, ModelError> {
        let t = Instant::now();
        let v = self.post(&self.request_body(req))?;
        self.parse_reply(&v, t.elapsed().as_secs_f64() * 1000.0)
    }

    fn pick_app(&self, query: &str, candidates: &[String]) -> Result<Option<usize>, ModelError> {
        if candidates.is_empty() {
            return Ok(None);
        }
        let list: String = candidates
            .iter()
            .enumerate()
            .map(|(i, c)| format!("{i}: {c}"))
            .collect::<Vec<_>>()
            .join("\n");
        let mut body = json!({
            "model": self.model,
            "messages": [
                {"role": "system", "content": "You match what a user said to one installed app. Reply with JSON {\"choice\": n} where n is the number of the app they most likely meant, or -1 if none of them clearly fits. Never guess."},
                {"role": "user", "content": format!("The user said: \"{query}\"\nInstalled apps:\n{list}")},
            ],
            "temperature": 0,
            "max_tokens": 30,
            "response_format": {"type": "json_schema", "json_schema": {"name": "pick", "strict": self.flavor == Flavor::LlamaServer,
                "schema": {"type": "object", "properties": {"choice": {"type": "integer"}}, "required": ["choice"], "additionalProperties": false}}},
        });
        if self.flavor == Flavor::LlamaServer {
            body["chat_template_kwargs"] = json!({"enable_thinking": false});
        }
        let v = self.post(&body)?;
        let content = v["choices"][0]["message"]["content"].as_str().unwrap_or("");
        let parsed: Value = serde_json::from_str(content.trim())
            .map_err(|e| ModelError::BadReply(e.to_string()))?;
        Ok(parsed["choice"]
            .as_i64()
            .filter(|n| *n >= 0 && (*n as usize) < candidates.len())
            .map(|n| n as usize))
    }
}

#[allow(dead_code)]
fn _unused(_: Decision) {
    let _ = decision_from_value;
}
