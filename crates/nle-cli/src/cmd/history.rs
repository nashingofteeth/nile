//! `nile history`: the undo/redo log of one sequence, read-only.
//!
//! Like `nile show`, this loads the project and the history sidecar straight
//! from disk: no session lock, no save, no revision change. The log is
//! derived from the stored stacks, newest applied first, then the redo stack
//! in redo order.

use std::path::Path;

use anyhow::Result;

use nle_core::Project;
use nle_core::edit::{Histories, HistoryEntryState};
use nle_protocol::HistoryList;

use crate::history_view::{REDO_DIVIDER, actor_label, now_ms, relative_age};
use crate::say;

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
    let histories = Histories::load_project(project_path).unwrap_or_default();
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
