use thiserror::Error;

use crate::provenance::Actor;

/// Why an intent operation was refused.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum IntentError {
    /// The store could not be read/written.
    #[error("intent store: {0}")]
    Io(String),
    /// A stored file is not valid JSON.
    #[error("intent {0}: {1}")]
    Json(u64, String),
    /// A field or transition is invalid.
    #[error("{0}")]
    Invalid(String),
    /// The id is not in the store.
    #[error("intent #{0} not found")]
    NotFound(u64),
    /// The actor may not perform this transition.
    #[error("actor {0:?} may not {1}")]
    Refused(Actor, &'static str),
    /// A projected report could not flatten the sequence's nested windows.
    #[error(transparent)]
    Flatten(#[from] crate::FlattenError),
}
