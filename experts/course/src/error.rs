//! One error type for the expert: protocol, store, parsing and project shape.

use std::path::PathBuf;
use std::time::Duration;

use nle_expert_kit::{CapabilityError, ManifestError, StoreError};
use nle_protocol::ClientError;

/// Why a course command could not finish.
#[derive(Debug, thiserror::Error)]
pub enum CourseError {
    /// The expert manifest is invalid.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    /// The server does not serve what the manifest asks for.
    #[error(transparent)]
    Capability(#[from] CapabilityError),
    /// The expert workspace could not be opened or written.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// A protocol call failed.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// A file could not be read or written.
    #[error("{path}: {detail}")]
    Io {
        /// The path involved.
        path: PathBuf,
        /// The operating-system error.
        detail: String,
    },
    /// JSON input or output did not parse.
    #[error("{path}: {detail}")]
    Json {
        /// The path involved.
        path: PathBuf,
        /// The parser's message.
        detail: String,
    },
    /// A switcher log did not parse.
    #[error(transparent)]
    Atem(#[from] nle_core::atem::AtemError),
    /// The command or project shape is not acceptable.
    #[error("{0}")]
    Invalid(String),
    /// The model transport or answer failed.
    #[error("{0}")]
    Mining(String),
    /// The model did not finish before the deadline.
    #[error("the model did not finish within {0:?}")]
    MinerTimeout(Duration),
}

impl CourseError {
    /// Wrap an I/O error with the path that failed.
    pub fn io(path: impl Into<PathBuf>, error: std::io::Error) -> Self {
        Self::Io {
            path: path.into(),
            detail: error.to_string(),
        }
    }

    /// Wrap a JSON error with the path that failed.
    pub fn json(path: impl Into<PathBuf>, error: serde_json::Error) -> Self {
        Self::Json {
            path: path.into(),
            detail: error.to_string(),
        }
    }
}
