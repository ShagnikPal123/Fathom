use crate::{ActError, ActOptions, ActResult, Action, Observation, ObserveRequest};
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
pub trait Platform {
    fn observe(&self, req: &ObserveRequest) -> Result<Observation, PlatformError>;

    /// Everything the user can open by name (cached; `refresh` forces a rebuild).
    fn app_index(&self, _refresh: bool) -> Result<Vec<crate::AppEntry>, PlatformError> {
        Ok(vec![])
    }

    /// Carry out one action. `observation_id` is the `Observation::id` the caller
    /// read element refs from; refs from any other observation are rejected as stale.
    fn act(
        &self,
        observation_id: u64,
        action: &Action,
        opts: &ActOptions,
    ) -> Result<ActResult, ActError>;
}
