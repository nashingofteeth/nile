//! Serializable pure snapshots of the undo stacks.

use super::*;

impl History {
    /// Serializable snapshot of this stack's undo entries. Both stacks are
    /// stored: `nile redo` runs in its own process, so a session-only redo
    /// stack would make it permanently empty.
    pub fn state(&self) -> HistoryState {
        HistoryState {
            done: self.done.clone(),
            undone: self.undone.clone(),
        }
    }

    /// Rebuild a [`History`] from a snapshot, honouring the depth cap.
    pub fn restore(state: HistoryState) -> Self {
        let mut done = state.done;
        if done.len() > MAX_HISTORY {
            let excess = done.len() - MAX_HISTORY;
            done.drain(0..excess);
        }
        let mut undone = state.undone;
        if undone.len() > MAX_HISTORY {
            let excess = undone.len() - MAX_HISTORY;
            undone.drain(0..excess);
        }
        Self {
            done,
            undone,
            actor: Actor::Human,
            defer_cap: false,
            warnings: Vec::new(),
            defer_annotations: false,
            batch_added: 0,
        }
    }
}

impl Histories {
    /// Serializable snapshot of every sequence's stacks, stamped with
    /// [`HISTORY_VERSION`].
    pub fn state(&self) -> HistoriesState {
        HistoriesState {
            version: HISTORY_VERSION,
            stacks: self
                .stacks
                .iter()
                .map(|(sequence, history)| (*sequence, history.state()))
                .collect(),
        }
    }

    /// Rebuild the set from a snapshot, restoring each sequence's cap.
    pub fn restore(state: HistoriesState) -> Self {
        let mut restored = Self::default();
        for (sequence, history) in state.stacks {
            restored.stacks.insert(sequence, History::restore(history));
        }
        restored
    }
}
