//! Durable per-project state and sidecars for nile.
//!
//! `nle-core` owns the pure timeline model; this crate owns everything that
//! reads or writes it on disk. Stores live under `.nile/project-<name>/` beside
//! the project file, and project/report sidecars stay beside their target.
//!
//! The public API uses extension traits (`ProjectStore`, `DocumentStore`,
//! `HistoriesStore`, `RenderReportStore`, `ApprovalPolicyStore`) so existing
//! method spellings such as `Project::load(path)` keep working when the trait
//! is in scope, while `nle-core` remains free of filesystem dependencies.

#![warn(missing_docs)]

mod analysis;
mod document;
mod history;
mod intent;
mod jobs;
mod project;
mod register;
mod report;
pub mod state;

pub use analysis::{AnalysisStores, ProductFreshness, ProductStore, TranscriptStore};
pub use document::DocumentStore;
pub use history::HistoriesStore;
pub use intent::{ApprovalPolicyStore, IntentStore};
pub use jobs::{JobStore, TempSweep, output_identity};
pub use project::ProjectStore;
pub use register::{load_register, load_register_without_migration, register_path, save_register};
pub use report::RenderReportStore;

/// Traits needed to call the persistence methods on `nle-core` types.
///
/// Import this module (`use nle_store::prelude::*;`) wherever `Project::load`,
/// `Document::save`, `Histories::load_project`, `RenderReport::load` or
/// `ApprovalPolicy::load` is used.
pub mod prelude {
    pub use super::{
        ApprovalPolicyStore, DocumentStore, HistoriesStore, ProductFreshness, ProjectStore,
        RenderReportStore,
    };
}

#[cfg(test)]
mod tests;
