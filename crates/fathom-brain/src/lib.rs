//! Model backends for the agent loop. All of them implement `fathom_core::Model`.
//!
//! - `LocalLlama`: llama.cpp `llama-server` child process (default local brain)
//! - `OpenAiCompat`: any OpenAI-style `/chat/completions` endpoint (Ollama, LM Studio, ...)
//! - `Claude`: the Anthropic Messages API

mod claude;
mod config;
mod local;
mod openai;

pub use claude::{Claude, DEFAULT_MODEL as DEFAULT_CLAUDE_MODEL, tool_input_schema};
pub use config::{BrainConfig, BrainKind, build_model};
pub use local::{LocalConfig, LocalLlama, idle_expired};
pub use openai::{Flavor, OpenAiCompat};
