//! `nile history`: the undo/redo log of one sequence, read-only.
//!
//! Like `nile show`, this loads the project and the history sidecar straight
//! from disk: no session lock, no save, no revision change. The log is
//! derived from the stored stacks, newest applied first, then the redo stack
//! in redo order.

use nle_store::prelude::*;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::Result;

use nle_core::Project;
use nle_core::edit::{Histories, HistoryEntryState};
use nle_protocol::HistoryList;

use crate::history_view::{REDO_DIVIDER, actor_label, now_ms, relative_age};
use crate::say;

/// Read the history sidecar without the migrating loader. `load_project`
/// copies a legacy adjacent sidecar into `.nile/<project-id>/`; a review command
/// must not write. The legacy file is still read when the current one is
/// absent; only `NotFound` means "no history", so a corrupt or old-version
/// sidecar is reported, never silently replaced by an empty stack.
fn load_read_only(project_path: &Path) -> Result<Histories> {
    let current = Histories::sidecar_path(project_path);
    match Histories::load(&current) {
        Ok(histories) => Ok(histories),
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let old_stem = nle_store::state::legacy_stem_history_path(project_path);
            if old_stem.exists() {
                anyhow::bail!(
                    "history at {} uses the old .nile/<stem>/ layout; run \
                     `nile project migrate` to back it up and reset it",
                    old_stem.display()
                );
            }
            let legacy = nle_store::state::legacy_history_path(project_path);
            match Histories::load(&legacy) {
                Ok(histories) => Ok(histories),
                Err(error) if error.kind() == ErrorKind::NotFound => Ok(Histories::default()),
                Err(error) => Err(error.into()),
            }
        }
        Err(error) => Err(error.into()),
    }
}

pub(crate) fn cmd_history(
    project_path: &Path,
    json: bool,
    sequence: Option<u32>,
    limit: Option<usize>,
) -> Result<()> {
    let project = Project::load(project_path)?;
    let sequence = sequence.unwrap_or_else(|| project.active_id());
    if project.sequence(sequence).is_none() {
        anyhow::bail!("no sequence #{sequence}");
    }
    let histories = load_read_only(project_path)?;
    let history = histories.get(sequence);
    let depth = history.map_or(0, |history| history.depth() as u64);
    let mut entries = history.map(|history| history.log()).unwrap_or_default();
    let total = entries.len();
    if let Some(limit) = limit {
        entries.truncate(limit);
    }

    if json {
        say!(
            "{}",
            serde_json::to_string_pretty(&HistoryList {
                sequence,
                depth,
                entries,
            })?
        );
        return Ok(());
    }
    if total == 0 {
        say!("no history for sequence #{sequence}");
        return Ok(());
    }

    let now = now_ms();
    let mut shown_redo = false;
    for entry in entries {
        if entry.state == HistoryEntryState::Undone && !shown_redo {
            say!("{REDO_DIVIDER}");
            shown_redo = true;
        }
        let state = match entry.state {
            HistoryEntryState::Done => "done",
            HistoryEntryState::Undone => "redo",
        };
        say!(
            "#{} {} · {} · {} · {} · frame {}",
            entry.position,
            state,
            relative_age(now, entry.provenance.at),
            actor_label(&entry.provenance.actor),
            entry.desc,
            entry.playhead
        );
    }
    Ok(())
}
