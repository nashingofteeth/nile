//! `history.list`: the read-only undo/redo log of one sequence.
//!
//! Like `annotation.check` and `project.show`, this is a read: no revision
//! bump, save, history entry or event. The stacks live per sequence, so an
//! explicit `sequence` addresses that stack even when another sequence is
//! active; absent means the active one.

use nle_core::History;
use nle_protocol::{HistoryList, Reply, RpcError};

use super::ServeHandler;

impl ServeHandler {
    pub(super) fn history_list(&self, sequence: Option<u32>) -> Result<Reply, RpcError> {
        let project = self.session.project();
        let sequence = sequence.unwrap_or_else(|| project.active_id());
        if project.sequence(sequence).is_none() {
            return Err(RpcError::invalid_params(format!(
                "sequence #{sequence} not found"
            )));
        }
        let history = self.session.histories().and_then(|all| all.get(sequence));
        Ok(Reply::History(HistoryList {
            sequence,
            depth: history.map_or(0, |history| history.depth() as u64),
            entries: history.map(History::log).unwrap_or_default(),
        }))
    }
}
