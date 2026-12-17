//! Error types for `hookloom-core`.

use thiserror::Error;

/// Unified error type returned by `hookloom-core` operations.
#[derive(Debug, Error)]
#[non_exhaustive]
pub enum HookloomError {
    /// Invalid JSON syntax or payload shape.
    #[error("{0}")]
    InvalidPayload(String),

    /// Invalid or incompatible registry document.
    #[error("{0}")]
    Registry(String),

    /// Missing named field required by a matcher or permission rule.
    #[error("{0}")]
    MissingField(String),

    /// Invalid regular expression in a matcher or filter.
    #[error("invalid regular expression `{pattern}`: {message}")]
    InvalidRegex {
        /// Pattern string that failed to compile.
        pattern: String,
        /// Underlying regex error description.
        message: String,
    },

    /// Unsupported handler invocation configuration (for example PowerShell outside Windows).
    #[error("{0}")]
    UnsupportedInvocation(String),

    /// Advisory lock already held by another `hookloom` process.
    #[error("{0}")]
    Locked(String),

    /// Filesystem or OS process I/O error.
    #[error("{0}")]
    Io(#[from] std::io::Error),

    /// Underlying `agent-session` IR/sync error.
    #[error(transparent)]
    AgentSession(#[from] agent_session::Error),
}
