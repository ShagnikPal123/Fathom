//! Run the MCP server over stdio against the mock backend, to check wiring from Claude Code / Claude desktop:
//! `claude mcp add fathom-mock -- cargo run -q -p fathom-mcp --example stdio_mock`
use std::sync::Arc;

use fathom_mcp::{FathomServer, MockBackend};
use rmcp::{ServiceExt, transport::stdio};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    FathomServer::new(Arc::new(MockBackend::default()))
        .serve(stdio())
        .await?
        .waiting()
        .await?;
    Ok(())
}
