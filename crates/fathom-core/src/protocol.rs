//! The JSON a model answers with: one flat action object per step, enforced by a strict
//! schema (the benchmark found the schema mattered more than the model). Shared by every
//! backend so all of them speak the same vocabulary.

use crate::{Action, Decision, Direction, MouseButton, Side, Target, WindowOp, model::Effort};
use serde_json::{Value, json};

pub const SYSTEM_PROMPT: &str = "You are Fathom, a desktop agent that operates Windows through UI Automation. \
Each turn you see an outline of the focused window and choose exactly ONE next action as JSON.\n\
Actions: click{element_id}, double_click{element_id}, right_click{element_id}, type{element_id,text}, key{keys}, \
scroll{element_id,direction}, focus_window{title}, open_app{name}, set_value{element_id,value}, toggle{element_id}, \
select{element_id}, window{title,op}, move_window{title,monitor,side}, done{summary}, fail{reason}.\n\
Rules: element_id comes from the outline [id]; never guess coordinates; keys look like ctrl+s or enter; \
use done as soon as the task is complete: if your last action worked and the outline (or its value) already shows the result, answer done instead of repeating it; use fail only if it cannot be done; \
never repeat an action that already had no effect; reply with JSON only.\n\
Understand the person: if they changed their mind (no wait, actually, instead, scratch that) follow only their LAST instruction; \
\"don't X, instead Y\" means do Y and never X. \"random\", \"any\", \"whatever\" and \"surprise me\" mean YOU choose one concrete option right now: \
make the value up yourself (type random numbers like 48 17 93) or click any one real, visible candidate from the outline; never ask which, never hover around or explore, never just echo their words back. \
Type the user's own words only when they asked for that exact text. If the target is not on screen, scroll or open it; use fail with the reason only when it truly cannot be done.";

/// The strict schema: one variant per action with its required fields.
pub fn action_schema() -> Value {
    let id = json!({"type": "integer"});
    let s = json!({"type": "string"});
    let variant = |name: &str, props: Value, req: &[&str]| {
        let mut p = props;
        p["action"] = json!({"const": name});
        let mut r = vec!["action"];
        r.extend_from_slice(req);
        json!({"type": "object", "properties": p, "required": r, "additionalProperties": false})
    };
    json!({
        "anyOf": [
            variant("click", json!({"element_id": id}), &["element_id"]),
            variant("double_click", json!({"element_id": id}), &["element_id"]),
            variant("right_click", json!({"element_id": id}), &["element_id"]),
            variant("type", json!({"element_id": id, "text": s}), &["element_id", "text"]),
            variant("key", json!({"keys": s}), &["keys"]),
            variant("scroll", json!({"element_id": id, "direction": {"enum": ["up","down","left","right"]}}), &["element_id", "direction"]),
            variant("focus_window", json!({"title": s}), &["title"]),
            variant("open_app", json!({"name": s}), &["name"]),
            variant("set_value", json!({"element_id": id, "value": s}), &["element_id", "value"]),
            variant("toggle", json!({"element_id": id}), &["element_id"]),
            variant("select", json!({"element_id": id}), &["element_id"]),
            variant("window", json!({"title": s, "op": {"enum": ["minimize","maximize","restore","close"]}}), &["title", "op"]),
            variant("move_window", json!({"title": s, "monitor": s, "side": {"enum": ["left","right","full"]}}), &["title", "monitor", "side"]),
            variant("done", json!({"summary": s}), &["summary"]),
            variant("fail", json!({"reason": s}), &["reason"]),
        ]
    })
}

fn get_str(v: &Value, k: &str) -> Result<String, String> {
    v.get(k)
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| format!("missing string field '{k}'"))
}

fn get_id(v: &Value) -> Result<Target, String> {
    v.get("element_id")
        .and_then(Value::as_u64)
        .map(|n| Target::Ref(n as u32))
        .ok_or_else(|| "missing integer field 'element_id'".to_string())
}

fn opt_id(v: &Value) -> Option<Target> {
    v.get("element_id")
        .and_then(Value::as_u64)
        .map(|n| Target::Ref(n as u32))
}

/// Parse a model reply (possibly wrapped in prose or a code fence) into a decision.
pub fn parse_decision(text: &str) -> Result<Decision, String> {
    let start = text.find('{').ok_or("no JSON object in the reply")?;
    let end = text.rfind('}').ok_or("no JSON object in the reply")?;
    let v: Value =
        serde_json::from_str(&text[start..=end]).map_err(|e| format!("bad JSON: {e}"))?;
    decision_from_value(&v)
}

pub fn decision_from_value(v: &Value) -> Result<Decision, String> {
    let name = get_str(v, "action")?;
    let btn = |b: MouseButton, count: u32, v: &Value| -> Result<Action, String> {
        Ok(Action::Click {
            target: Some(get_id(v)?),
            x: None,
            y: None,
            button: b,
            count,
        })
    };
    let act = match name.as_str() {
        "done" => return Ok(Decision::Done(get_str(v, "summary").unwrap_or_default())),
        "fail" => return Ok(Decision::Fail(get_str(v, "reason").unwrap_or_default())),
        "click" => btn(MouseButton::Left, 1, v)?,
        "double_click" => btn(MouseButton::Left, 2, v)?,
        "right_click" => btn(MouseButton::Right, 1, v)?,
        "type" => Action::Type {
            text: get_str(v, "text")?,
            target: opt_id(v),
        },
        "key" => {
            let k = get_str(v, "keys")?;
            crate::parse_chord(&k).map_err(|e| format!("bad key '{k}': {e}"))?;
            Action::Key {
                chord: k,
                window: None,
            }
        }
        "scroll" => Action::Scroll {
            target: opt_id(v),
            direction: match get_str(v, "direction")?.as_str() {
                "up" => Direction::Up,
                "left" => Direction::Left,
                "right" => Direction::Right,
                _ => Direction::Down,
            },
            pages: 1.0,
        },
        "focus_window" => Action::FocusWindow {
            title: get_str(v, "title")?,
        },
        "open_app" => Action::LaunchApp {
            name: get_str(v, "name")?,
            wait_ms: None,
        },
        "set_value" => Action::SetValue {
            target: get_id(v)?,
            value: get_str(v, "value")?,
        },
        "toggle" => Action::Toggle { target: get_id(v)? },
        "select" => Action::Select { target: get_id(v)? },
        "window" => Action::WindowOp {
            title: get_str(v, "title")?,
            op: match get_str(v, "op")?.as_str() {
                "minimize" => WindowOp::Minimize,
                "maximize" => WindowOp::Maximize,
                "close" => WindowOp::Close,
                _ => WindowOp::Restore,
            },
        },
        "move_window" => Action::WindowMove {
            title: get_str(v, "title")?,
            monitor: get_str(v, "monitor")?,
            side: match get_str(v, "side").unwrap_or_default().as_str() {
                "left" => Side::Left,
                "right" => Side::Right,
                _ => Side::Full,
            },
        },
        other => return Err(format!("unknown action '{other}'")),
    };
    Ok(Decision::Act(act))
}

/// Describe an action the way the model's vocabulary names it (for history lines).
pub fn describe(a: &Action) -> String {
    serde_json::to_string(a).unwrap_or_else(|_| a.verb().to_string())
}

/// The user-turn text for a step. Outline first (it changes), then task and history, so a
/// server that caches the prompt prefix reuses the system prompt at least.
pub fn user_prompt(req: &crate::StepRequest<'_>, use_diff: bool) -> String {
    let mut s = String::new();
    match (&req.outline.diff, use_diff) {
        (Some(d), true) => {
            s.push_str("Screen (only what changed since your last action):\n");
            s.push_str(d);
        }
        _ => {
            s.push_str("Screen:\n");
            s.push_str(&req.outline.full);
        }
    }
    s.push_str("\n\nTask: ");
    s.push_str(req.task);
    if !req.history.is_empty() {
        s.push_str("\nSo far:\n");
        let skip = req.history.len().saturating_sub(8);
        for h in &req.history[skip..] {
            s.push_str(&format!(
                "{}. {} -> {}{}\n",
                h.step,
                describe(&h.action),
                h.outcome,
                match h.changed {
                    Some(true) => " (screen changed)",
                    Some(false) => " (screen did NOT change)",
                    None => "",
                }
            ));
        }
    }
    if req.effort == Effort::Instant {
        s.push_str("\nGive the single best next action.");
    } else {
        s.push_str("\nWhat is the single next action?");
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_has_every_variant() {
        let s = action_schema();
        assert_eq!(s["anyOf"].as_array().unwrap().len(), 15);
        let click = &s["anyOf"][0];
        assert_eq!(click["required"], json!(["action", "element_id"]));
        assert_eq!(click["additionalProperties"], json!(false));
    }

    #[test]
    fn parses_every_action() {
        let d = |t: &str| parse_decision(t).unwrap();
        assert_eq!(
            d(r#"{"action":"click","element_id":25}"#),
            Decision::Act(Action::Click {
                target: Some(Target::Ref(25)),
                x: None,
                y: None,
                button: MouseButton::Left,
                count: 1
            })
        );
        assert!(matches!(
            d("sure!\n```json\n{\"action\":\"type\",\"element_id\":44,\"text\":\"hi\"}\n```"),
            Decision::Act(Action::Type { ref text, .. }) if text == "hi"
        ));
        assert!(matches!(
            d(r#"{"action":"key","keys":"ctrl+s"}"#),
            Decision::Act(Action::Key { .. })
        ));
        assert_eq!(
            d(r#"{"action":"done","summary":"ok"}"#),
            Decision::Done("ok".into())
        );
        assert!(matches!(
            d(r#"{"action":"move_window","title":"x","monitor":"second screen","side":"left"}"#),
            Decision::Act(Action::WindowMove {
                side: Side::Left,
                ..
            })
        ));
    }

    #[test]
    fn rejects_bad_replies() {
        assert!(parse_decision("no json here").is_err());
        assert!(parse_decision(r#"{"action":"click"}"#).is_err());
        assert!(parse_decision(r#"{"action":"key","keys":"ctrl+"}"#).is_err());
        assert!(parse_decision(r#"{"action":"selectAll"}"#).is_err());
    }
}
