//! Intents: an expert's proposed edit; proposed, approved or skipped intents
//! apply directly (approval and skip are optional review states).
//!
//! Intents are nile state beside the project (`.nile/<project-id>/intents/`), not
//! project state: proposing, approving or rejecting never bumps the project
//! revision or history. Applying one is the only project write, and it is one
//! CAS/undo batch.
//!
//! nile treats the payload as opaque expert JSON. The typed parts are generic:
//! an optional `IntentSequence` (create/derive), catalog `Action`s and timeline

mod error;
mod evidence;
mod model;
mod validation;

pub use error::*;
pub use evidence::*;
pub use model::*;

#[cfg(test)]
mod tests;
