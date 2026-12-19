//! Model backends for the agent loop. All of them implement `fathom_core::Model`.
//!
//! - `LocalLlama`: llama.cpp `llama-server` child process (default local brain)
//! - `OpenAiCompat`: any OpenAI-style `/chat/completions` endpoint (Ollama, LM Studio, ...)
//! - `Claude`: the Anthropic Messages API
//! - `Parallel`: a fast model and a stronger backup racing; the backup also checks the fast one

pub mod catalog;
mod claude;
mod config;
mod local;
mod openai;
mod parallel;

pub use claude::{Claude, DEFAULT_MODEL as DEFAULT_CLAUDE_MODEL, tool_input_schema};
pub use config::{BackupMode, BrainConfig, BrainKind, build_model};
pub use local::{LocalConfig, LocalLlama, idle_expired, supported_args};
pub use openai::{Flavor, OpenAiCompat};
pub use parallel::{Parallel, RaceTuning, disagrees};
