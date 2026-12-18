//! `fathom-mcp`: MCP server and phone-steering page for Fathom.
//!
//! Compiled and unit-tested against [`MockBackend`]; wiring to the real agent is one
//! `impl Backend` in the app crate.

pub mod backend;
pub mod phone;
pub mod server;

pub use backend::{Backend, BackendError, MockBackend};
pub use server::FathomServer;
