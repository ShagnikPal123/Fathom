//! Request/response correctness of the HTTP backends against a local mock server.

use fathom_brain::{Claude, Flavor, OpenAiCompat};
use fathom_core::{Action, Decision, Effort, HistoryItem, Model, ModelError, Outline, StepRequest};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};

type Captured = Arc<Mutex<Vec<(String, Vec<(String, String)>, Value)>>>;

/// Serve the given (status, body) replies in order; capture url, headers and JSON body.
fn mock(replies: Vec<(u16, Value)>) -> (String, Captured) {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!(
        "http://127.0.0.1:{}",
        server.server_addr().to_ip().unwrap().port()
    );
    let cap: Captured = Arc::default();
    let cap2 = cap.clone();
    std::thread::spawn(move || {
        for (status, body) in replies {
            let mut req = server.recv().unwrap();
            let mut s = String::new();
            std::io::Read::read_to_string(req.as_reader(), &mut s).unwrap();
            let headers = req
                .headers()
                .iter()
                .map(|h| (h.field.to_string().to_lowercase(), h.value.to_string()))
                .collect();
            cap2.lock().unwrap().push((
                req.url().to_string(),
                headers,
                serde_json::from_str(&s).unwrap_or(Value::Null),
            ));
            let resp = tiny_http::Response::from_string(body.to_string())
                .with_status_code(status)
                .with_header(
                    "content-type: application/json"
                        .parse::<tiny_http::Header>()
                        .unwrap(),
                );
            req.respond(resp).unwrap();
        }
    });
    (url, cap)
}

fn outline(full: &str, diff: Option<&str>) -> Outline {
    Outline {
        full: full.into(),
        diff: diff.map(str::to_string),
        nodes: 3,
        digest: 1,
    }
}

fn header<'a>(h: &'a [(String, String)], k: &str) -> Option<&'a str> {
    h.iter().find(|(n, _)| n == k).map(|(_, v)| v.as_str())
}

fn tool_reply(id: &str, input: Value, cache_read: u64) -> Value {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "claude-sonnet-5-5",
        "content": [{"type": "tool_use", "id": id, "name": "act", "input": input}],
        "stop_reason": "tool_use",
        "usage": {"input_tokens": 50, "output_tokens": 12, "cache_creation_input_tokens": 100, "cache_read_input_tokens": cache_read}
    })
}

#[test]
fn claude_request_and_response_shape() {
    let (url, cap) = mock(vec![
        (
            200,
            tool_reply(
                "toolu_A",
                json!({"action": "type", "element_id": 44, "text": "hi"}),
                0,
            ),
        ),
        (
            200,
            tool_reply(
                "toolu_B",
                json!({"action": "done", "summary": "typed"}),
                150,
            ),
        ),
    ]);
    let secret = "sk-ant-TEST-SECRET-123";
    let m = Claude::new(secret, None, Some(&url), Some("2026-10-21"));
    assert!(
        !format!("{m:?}").contains(secret),
        "key must never be printed"
    );

    let o1 = outline(
        "Window: \"Untitled - Notepad\"\n[44] Edit 'Text editor'",
        None,
    );
    let r1 = m
        .step(&StepRequest {
            task: "type hi",
            effort: Effort::Normal,
            step: 1,
            steps_this_run: 0,
            outline: &o1,
            history: &[],
            observation_id: 1,
        })
        .unwrap();
    assert!(matches!(r1.decision, Decision::Act(Action::Type { ref text, .. }) if text == "hi"));
    // Usage: total input = uncached + created + read; cached = read.
    assert_eq!(r1.usage.input_tokens, 150);
    assert_eq!(r1.usage.output_tokens, 12);

    let hist = vec![HistoryItem {
        step: 1,
        action: Action::Type {
            text: "hi".into(),
            target: None,
        },
        outcome: "ok: typed".into(),
        changed: Some(true),
        verified: true,
    }];
    let o2 = outline(
        "FULL OUTLINE SHOULD NOT BE SENT",
        Some("Window: \"Untitled - Notepad\"\n(40 unchanged lines omitted)\n[44] Edit =hi"),
    );
    let r2 = m
        .step(&StepRequest {
            task: "type hi",
            effort: Effort::Normal,
            step: 2,
            steps_this_run: 1,
            outline: &o2,
            history: &hist,
            observation_id: 2,
        })
        .unwrap();
    assert_eq!(r2.decision, Decision::Done("typed".into()));
    assert_eq!(r2.usage.cached_tokens, 150);

    let got = cap.lock().unwrap();
    let (path, headers, b1) = &got[0];
    assert_eq!(path, "/v1/messages");
    assert_eq!(header(headers, "x-api-key"), Some(secret));
    assert_eq!(header(headers, "anthropic-version"), Some("2026-10-21"));
    assert_eq!(b1["model"], "claude-sonnet-5-5");
    assert_eq!(b1["tool_choice"], json!({"type": "tool", "name": "act"}));
    assert_eq!(b1["tools"][0]["name"], "act");
    assert_eq!(b1["tools"][0]["input_schema"]["type"], "object");
    assert_eq!(
        b1["system"][0]["cache_control"],
        json!({"type": "ephemeral"})
    );
    assert!(
        b1["messages"][0]["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("[44] Edit 'Text editor'")
    );
    assert_eq!(b1["messages"].as_array().unwrap().len(), 1);
    assert!(
        !b1.to_string().contains(secret),
        "key must not be in the body"
    );

    // Second turn: assistant tool_use echoed, tool_result answers it, only the diff is sent.
    let b2 = &got[1].2;
    let msgs = b2["messages"].as_array().unwrap();
    assert_eq!(msgs.len(), 3);
    assert_eq!(msgs[1]["role"], "assistant");
    assert_eq!(msgs[1]["content"][0]["id"], "toolu_A");
    assert_eq!(msgs[2]["content"][0]["type"], "tool_result");
    assert_eq!(msgs[2]["content"][0]["tool_use_id"], "toolu_A");
    let text = msgs[2]["content"][1]["text"].as_str().unwrap();
    assert!(text.contains("only what changed") && text.contains("unchanged lines omitted"));
    assert!(!text.contains("FULL OUTLINE SHOULD NOT BE SENT"));
    // The newest user block carries the cache breakpoint; older ones do not.
    assert!(msgs[2]["content"][1].get("cache_control").is_some());
    assert!(msgs[0]["content"][0].get("cache_control").is_none());
}

#[test]
fn claude_bad_key_is_an_auth_error_without_leaking_it() {
    let (url, _) = mock(vec![(
        401,
        json!({"type": "error", "error": {"type": "authentication_error", "message": "invalid x-api-key"}}),
    )]);
    let m = Claude::new("sk-ant-WRONG", None, Some(&url), None);
    let o = outline("x", None);
    let e = m
        .step(&StepRequest {
            task: "t",
            effort: Effort::Normal,
            step: 1,
            steps_this_run: 0,
            outline: &o,
            history: &[],
            observation_id: 1,
        })
        .unwrap_err();
    assert!(matches!(e, ModelError::Auth(_)), "{e:?}");
    assert!(!e.to_string().contains("sk-ant-WRONG"));
}

#[test]
fn openai_compatible_request_and_parse() {
    let (url, cap) = mock(vec![(
        200,
        json!({
            "choices": [{"message": {"role": "assistant", "content": "{\"action\":\"key\",\"keys\":\"ctrl+s\"}"}}],
            "usage": {"prompt_tokens": 1700, "completion_tokens": 9, "prompt_tokens_details": {"cached_tokens": 1200}}
        }),
    )]);
    let m = OpenAiCompat::new(
        &format!("{url}/v1"),
        "qwen3:4b",
        Some("k-123".into()),
        Flavor::Generic,
    );
    let o = outline("Window: \"Notepad\"\n[25] MenuItem 'Save'", None);
    let r = m
        .step(&StepRequest {
            task: "save",
            effort: Effort::Instant,
            step: 1,
            steps_this_run: 0,
            outline: &o,
            history: &[],
            observation_id: 1,
        })
        .unwrap();
    assert_eq!(
        r.decision,
        Decision::Act(Action::Key {
            chord: "ctrl+s".into(),
            window: None
        })
    );
    assert_eq!((r.usage.input_tokens, r.usage.cached_tokens), (1700, 1200));
    let got = cap.lock().unwrap();
    assert_eq!(got[0].0, "/v1/chat/completions");
    assert_eq!(header(&got[0].1, "authorization"), Some("Bearer k-123"));
    let b = &got[0].2;
    assert_eq!(b["model"], "qwen3:4b");
    assert_eq!(b["messages"][0]["role"], "system");
    assert_eq!(b["response_format"]["type"], "json_schema");
    assert!(
        b.get("cache_prompt").is_none(),
        "generic endpoints get no llama-only fields"
    );
}

#[test]
fn openai_pick_app() {
    let (url, _) = mock(vec![(
        200,
        json!({"choices": [{"message": {"content": "{\"choice\": 1}"}}]}),
    )]);
    let m = OpenAiCompat::new(&format!("{url}/v1"), "m", None, Flavor::Generic);
    let c = vec!["Notepad".to_string(), "Crate".to_string()];
    assert_eq!(m.pick_app("my music app", &c).unwrap(), Some(1));
}
