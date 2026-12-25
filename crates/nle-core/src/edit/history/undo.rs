use super::*;

impl History {
    /// Undo the newest change: move it to the redo stack and restore the
    /// project. A refused substitution leaves the project untouched.
    pub fn undo(&mut self, project: &mut Project) -> Result<UndoOutcome, EditError> {
        let change = self.done.last().ok_or(EditError::NothingToUndo)?.clone();
        let outcome = UndoOutcome {
            desc: change.desc().to_string(),
            playhead: change.playhead(),
            provenance: change.provenance().clone(),
        };
        // Snapshot the whole project so a refused substitution (the live
        // state no longer matches the recorded side) leaves it untouched.
        let snapshot = project.clone();
        if let Err(e) = substitute(project, &change, false) {
            *project = snapshot;
            return Err(e);
        }
        self.done.pop();
        self.undone.push(change);
        project.bump_revision();
        Ok(outcome)
    }

    /// Redo the newest undone change: move it back to the undo stack and
    /// apply it.
    pub fn redo(&mut self, project: &mut Project) -> Result<UndoOutcome, EditError> {
        let change = self.undone.last().ok_or(EditError::NothingToRedo)?.clone();
        let outcome = UndoOutcome {
            desc: change.desc().to_string(),
            playhead: change.playhead(),
            provenance: change.provenance().clone(),
        };
        let snapshot = project.clone();
        if let Err(e) = substitute(project, &change, true) {
            *project = snapshot;
            return Err(e);
        }
        self.undone.pop();
        self.done.push(change);
        project.bump_revision();
        Ok(outcome)
    }

    /// Wrap the newest `count` changes in one `Change::Group`, so a batch of
    /// actions undoes as a single step. The group's anchor is the caller's
    /// batch `from`; its provenance is the session's current actor.
    pub(crate) fn group_newest(
        &mut self,
        count: usize,
        desc: String,
        playhead: i64,
    ) -> Result<(), EditError> {
        if count < 2 || count > self.done.len() {
            return Err(EditError::History(format!(
                "cannot group {count} history entries"
            )));
        }
        let changes = self.done.split_off(self.done.len() - count);
        let provenance = self.provenance();
        self.done.push(Change::Group(GroupChange {
            changes,
            desc,
            playhead,
            provenance,
        }));
        Ok(())
    }

    /// Test-only access to grouping for store tests; production callers use
    /// the crate-private method.
    #[cfg(any(test, feature = "testing"))]
    pub fn group_newest_for_test(
        &mut self,
        count: usize,
        desc: String,
        playhead: i64,
    ) -> Result<(), EditError> {
        self.group_newest(count, desc, playhead)
    }

    /// Whether there is something to undo.
    pub fn can_undo(&self) -> bool {
        !self.done.is_empty()
    }

    /// Whether there is something to redo.
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }

    /// Number of entries on the undo stack.
    pub fn depth(&self) -> usize {
        self.done.len()
    }

    /// A read-only snapshot of both stacks for review: newest applied first
    /// (`done` reversed), then the redo stack in redo order (`undone`
    /// reversed, so the next redo is first). `position` is 1-based within its
    /// own state; the stacks stay private, so this cannot be used to edit
    /// them.
    pub fn log(&self) -> Vec<HistoryEntry> {
        let done =
            self.done.iter().rev().enumerate().map(|(index, change)| {
                HistoryEntry::new(index + 1, HistoryEntryState::Done, change)
            });
        let undone =
            self.undone.iter().rev().enumerate().map(|(index, change)| {
                HistoryEntry::new(index + 1, HistoryEntryState::Undone, change)
            });
        done.chain(undone).collect()
    }
}
