use std::fmt;

/// Error returned by an [`crate::ports::AppProvider`] without aborting the
/// remaining providers.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{provider}: {message}")]
pub struct ProviderError {
    pub provider: &'static str,
    pub message: String,
}

impl ProviderError {
    pub fn new(provider: &'static str, message: impl fmt::Display) -> Self {
        Self {
            provider,
            message: message.to_string(),
        }
    }
}
