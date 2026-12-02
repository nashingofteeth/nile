//! Plan preconditions: the sequence an intent edits must already have a rate.

use nle_core::Project;

use crate::error::Error;

/// Refuse `sequence` when it has no frame rate.
///
/// A derive inherits the source sequence's rate, and an in-place intent edits
/// its target's grid, so the sequence an intent addresses must already have a
/// rate or the eventual export fails with the engine's opaque "add a clip
/// first". A video-clip paste or `nile add` fills it; an audio-only insert
/// does not, so a rate-less source is still refused.
pub fn preflight_sequence(project: &Project, sequence: u32) -> Result<(), Error> {
    if project
        .sequence(sequence)
        .is_some_and(|sequence| sequence.fps.is_none())
    {
        return Err(Error::NoBaseRate);
    }
    Ok(())
}

/// Refuse a project whose active sequence has no frame rate.
///
/// `plan` and `propose` derive from the active sequence, so that is the one
/// they must check. `deliver` instead checks the approved intent's own
/// `sequence`: it may name a non-active source sequence.
pub fn preflight(project: &Project) -> Result<(), Error> {
    preflight_sequence(project, project.active_id())
}
