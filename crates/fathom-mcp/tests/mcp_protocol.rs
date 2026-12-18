//! End-to-end MCP test: a real rmcp client talks to FathomServer over an in-memory pipe.
use std::sync::Arc;

use fathom_mcp::{FathomServer, MockBackend};
use rmcp::{
    ClientHandler, ServiceExt,
    model::{CallToolRequestParams, ClientConfig},
};
use serde_json::json;

struct C;
impl ClientHandler for C {
    fn get_info(&self) -> ClientConfig {
        ClientConfig::default()
    }
}

fn args(v: serde_json::Value) -> serde_json::Map<String, serde_json::Value> {
    v.as_object().unwrap().clone()
}

async fn connect() -> (
    Arc<MockBackend>,
    rmcp::service::RunningService<rmcp::RoleClient, C>,
) {
    let backend = Arc::new(MockBackend::default());
    let (st, ct) = tokio::io::duplex(1 << 20);
    let server = FathomServer::new(backend.clone());
    tokio::spawn(async move {
        server.serve(st).await.unwrap().waiting().await.unwrap();
    });
    (backend, C.serve(ct).await.unwrap())
}

fn text(r: &rmcp::model::CallToolResult) -> String {
    r.content
        .iter()
        .filter_map(|c| c.as_text())
        .map(|t| t.text.clone())
        .collect::<Vec<_>>()
        .join("\n")
}

#[tokio::test]
async fn lists_six_tools() {
    let (_b, c) = connect().await;
    let mut names: Vec<String> = c
        .list_all_tools()
        .await
        .unwrap()
        .into_iter()
        .map(|t| t.name.to_string())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "fathom_act",
            "fathom_observe",
            "fathom_resume",
            "fathom_status",
            "fathom_stop",
            "fathom_task"
        ]
    );
}

#[tokio::test]
async fn observe_then_act_then_stale() {
    let (_b, c) = connect().await;
    let o = c
        .call_tool(CallToolRequestParams::new("fathom_observe"))
        .await
        .unwrap();
    assert!(
        o.content.iter().any(|x| x.as_image().is_some()),
        "screenshot returned"
    );
    let t = text(&o);
    assert!(t.contains("obs-1") && t.contains("button \"OK\""));

    let ok = c
        .call_tool(
            CallToolRequestParams::new("fathom_act").with_arguments(args(
                json!({"observation_id":"obs-1","action":{"type":"invoke","target":2}}),
            )),
        )
        .await
        .unwrap();
    assert_eq!(ok.is_error, Some(false));
    assert!(text(&ok).contains("\"outcome\": \"done\""));

    // second observation makes obs-1 stale
    c.call_tool(
        CallToolRequestParams::new("fathom_observe")
            .with_arguments(args(json!({"screenshot":false}))),
    )
    .await
    .unwrap();
    let stale = c
        .call_tool(
            CallToolRequestParams::new("fathom_act").with_arguments(args(
                json!({"observation_id":"obs-1","action":{"type":"invoke","target":2}}),
            )),
        )
        .await
        .unwrap();
    assert_eq!(stale.is_error, Some(true));
    assert!(text(&stale).contains("stale"));
}

#[tokio::test]
async fn risky_action_needs_local_approval() {
    let (b, c) = connect().await;
    c.call_tool(CallToolRequestParams::new("fathom_observe"))
        .await
        .unwrap();
    let r = c
        .call_tool(
            CallToolRequestParams::new("fathom_act").with_arguments(args(
                json!({"observation_id":"obs-1","action":{"type":"invoke","target":3}}),
            )),
        )
        .await
        .unwrap();
    let t = text(&r);
    assert!(t.contains("needs_approval") && t.contains("appr-1"));
    let s = c
        .call_tool(CallToolRequestParams::new("fathom_status"))
        .await
        .unwrap();
    assert!(text(&s).contains("awaiting_approval"));
    assert!(b.log().iter().any(|l| l.starts_with("act:")));
}

#[tokio::test]
async fn task_stop_resume_and_validation() {
    let (b, c) = connect().await;
    let r = c
        .call_tool(
            CallToolRequestParams::new("fathom_task")
                .with_arguments(args(json!({"task":"  open Notepad "}))),
        )
        .await
        .unwrap();
    assert!(text(&r).contains("running") && text(&r).contains("open Notepad"));
    assert!(b.log().contains(&"task:open Notepad".to_string()));

    let empty = c
        .call_tool(
            CallToolRequestParams::new("fathom_task").with_arguments(args(json!({"task":"   "}))),
        )
        .await
        .unwrap();
    assert_eq!(empty.is_error, Some(true));
    let long = c
        .call_tool(
            CallToolRequestParams::new("fathom_task")
                .with_arguments(args(json!({"task":"x".repeat(5000)}))),
        )
        .await
        .unwrap();
    assert_eq!(long.is_error, Some(true));

    let s = c
        .call_tool(CallToolRequestParams::new("fathom_stop"))
        .await
        .unwrap();
    assert!(text(&s).contains("stopped"));
    let blocked = c
        .call_tool(
            CallToolRequestParams::new("fathom_task").with_arguments(args(json!({"task":"again"}))),
        )
        .await
        .unwrap();
    assert_eq!(blocked.is_error, Some(true));
    let rs = c
        .call_tool(CallToolRequestParams::new("fathom_resume"))
        .await
        .unwrap();
    assert!(text(&rs).contains("idle"));

    let bad = c
        .call_tool(
            CallToolRequestParams::new("fathom_act")
                .with_arguments(args(json!({"action":"click"}))),
        )
        .await;
    assert!(bad.is_err() || bad.unwrap().is_error == Some(true));
}
