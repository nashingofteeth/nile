//! Shared conventions for nile experts.
//!
//! An expert is a toolkit over the nile protocol, not a second engine. This
//! crate owns the parts every expert repeats: the `expert.json` manifest, the
//! capability check against a server's `hello.methods`, a connected
//! [`ExpertContext`], the intent draft/propose/apply helpers, and the
//! expert-owned artifact and case stores under `experts/<name>/`.
//!
//! nile itself never reads an expert manifest; the kit refuses to start on a
//! mismatch before the expert touches a project. The expert may propose,
//! preview and apply intents directly by default (approval/skip remain optional
//! legacy review states), but it has no API to approve, skip or reject one.
//!
//! ```no_run
//! use nle_expert_kit::{ExpertContext, Manifest};
//! # fn main() -> Result<(), Box<dyn std::error::Error>> {
//! let manifest = Manifest::load("experts/clip/expert.json".as_ref())?;
//! let mut context = ExpertContext::spawn_stdio(manifest, ".")?;
//! let draft = context
//!     .draft(1, "Cut the opener")
//!     .brief("keep the best take");
//! let intent = context.propose(draft)?;
//! let preview = context.preview_intent(intent.id)?;
//! # let _ = preview;
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

pub mod artifact;
pub mod case;
pub mod certification;
pub mod context;
mod fake;
pub mod intent;
pub mod manifest;
pub mod run;
mod store;

pub use artifact::ArtifactStore;
pub use case::{Case, CaseState, CaseStore};
pub use certification::{
    CERTIFICATION_SCHEMA, CertificationError, CertificationFailure, CertificationReport,
    CertificationStep, certification_path, load_certification, save_certification,
};
pub use context::{ContextError, ExpertContext};
pub use fake::FakeNile;
pub use intent::IntentDraft;
pub use manifest::{CapabilityError, Manifest, ManifestError};
pub use run::{
    RUN_SCHEMA, Run, RunDetailsMut, RunEvidence, RunOutput, RunRecord, RunStatus, apply_built,
    begin_run,
};
pub use store::{StoreError, ensure_dir_inside, fingerprint, workspace_inside};
