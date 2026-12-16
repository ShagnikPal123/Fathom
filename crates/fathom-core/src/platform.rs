use crate::{Observation, ObserveRequest};
use std::fmt;

#[derive(Debug)]
pub enum PlatformError {
    Unavailable(String),
    Backend(String),
}

impl fmt::Display for PlatformError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PlatformError::Unavailable(m) => write!(f, "unavailable: {m}"),
            PlatformError::Backend(m) => write!(f, "{m}"),
        }
    }
}

impl std::error::Error for PlatformError {}

/// The OS boundary. The agent loop only ever talks to this trait.
/// M1 is read-only; act methods arrive in M2.
pub trait Platform {
    fn observe(&self, req: &ObserveRequest) -> Result<Observation, PlatformError>;
}
