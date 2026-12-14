use nle_core::{Outcome as ActionOutcome, Seconds, frames_to_seconds, secs_f64};
use nle_protocol::{Event, Outcome as WireOutcome, PlayheadReply, Reply, RpcError};

use super::ServeHandler;

impl ServeHandler {
    /// Best-effort adoption for a read: a missing or unreadable project
    /// leaves the in-memory snapshot in place, so `history.list` and
    /// `project.show` keep working after the file is gone. A mutation calls
    /// [`Self::ensure_current`], which refuses instead of recreating it.
    pub(super) fn refresh_foreign(&mut self) {
        // Check the register before `reload`: the project/history reload also
        // re-reads and re-baselines the register, so the later stamp check
        // would miss a CLI `yank` beside the server.
        let foreign_register = self.session.register_changed();
        let _ = self.session.reload();
        let adopted = self.session.adopt_foreign_register();
        if foreign_register || adopted {
            // A file writer owns the register now; the reserved id 0 refuses
            // every live connection until one yanks it again. A foreign clear
            // leaves no register, so no owner.
            self.ownership.register_owner = self.session.has_register().then_some(0);
        }
    }

    /// Strict adoption for a mutation. A one-shot CLI edit beside `serve`
    /// used to be invisible and overwritten; after the reload the caller's
    /// stale `base_revision` is a conflict, and the CLI edit survives.
    pub(super) fn ensure_current(&mut self) -> Result<(), RpcError> {
        match self.session.reload() {
            Ok(_) => Ok(()),
            Err(error) => Err(RpcError::internal(format!(
                "the project changed on disk but could not be reloaded: {error}"
            ))),
        }
    }

    /// A register paste is a cross-call reference: refuse it when another
    /// connection filled the register, so a stale yank cannot insert someone
    /// else's clip. An empty owner (a fresh session) accepts anyone.
    pub(super) fn require_register_owner(&self) -> Result<(), RpcError> {
        match (self.ownership.register_owner, self.ownership.client) {
            (Some(owner), Some(client)) if owner != client => Err(RpcError::invalid_params_kind(
                "register_owned",
                format!(
                    "the yank register belongs to client {owner} — yank it here or pass an explicit segment"
                ),
            )),
            _ => Ok(()),
        }
    }

    pub(super) fn check_revision(&self, base_revision: u64) -> Result<(), RpcError> {
        if base_revision == self.session.revision() {
            Ok(())
        } else {
            Err(RpcError::revision_conflict(
                base_revision,
                self.session.revision(),
            ))
        }
    }

    pub(super) fn ensure_writable(&mut self) -> Result<(), RpcError> {
        match &self.poisoned {
            Some(reason) => Err(RpcError::internal(format!(
                "server is read-only after a failure: {reason}"
            ))),
            None => self.ensure_current(),
        }
    }

    pub(super) fn poison(&mut self, error: impl std::fmt::Display) -> RpcError {
        let message = error.to_string();
        self.poisoned = Some(message.clone());
        RpcError::internal(format!("save failed: {message}"))
    }

    pub(super) fn save_or_poison(
        &mut self,
        changed: bool,
        playhead_moved: bool,
    ) -> Result<(), RpcError> {
        if let Err(e) = self.session.save_if(changed, playhead_moved) {
            return Err(self.poison(e));
        }
        Ok(())
    }

    pub(super) fn save_project_or_poison(&mut self) -> Result<(), RpcError> {
        if let Err(e) = self.session.save_project() {
            return Err(self.poison(e));
        }
        Ok(())
    }

    /// One place for the wire's common outcome fields. `playhead` is passed
    /// explicitly because apply may reanchor it while preview reports the
    /// action's own result.
    pub(super) fn wire_outcome(
        &self,
        outcome: ActionOutcome,
        revision: u64,
        playhead: Option<Seconds>,
    ) -> WireOutcome {
        WireOutcome {
            revision,
            depth: self.session.depth() as u64,
            desc: outcome.desc,
            changed: outcome.changed,
            playhead,
            diff: None,
            warnings: Vec::new(),
            created: Vec::new(),
            anchor: None,
        }
    }

    /// The undo anchor: the request's `from`, or the shared playhead. Kept
    /// exact for the reply; the edit seam takes seconds.
    pub(super) fn anchor(&self, from: Option<Seconds>) -> Seconds {
        from.unwrap_or(self.session.project().playhead)
    }

    /// A history frame as exact timeline seconds. Without an fps the model's
    /// frame is a second (the same fallback `frame_to_secs` uses). An extreme
    /// rate can make the frame unrepresentable; refuse it with a clear error
    /// instead of panicking in the rational division.
    pub(super) fn frame_seconds(&self, frame: i64) -> Result<Seconds, RpcError> {
        match self.session.project().fps.as_ref() {
            Some(fps) => frames_to_seconds(frame, *fps).ok_or_else(|| {
                RpcError::internal(format!(
                    "playhead frame {frame} is not representable at the project frame rate"
                ))
            }),
            None => Ok(Seconds::from_integer(frame)),
        }
    }

    /// Move the shared cursor. Session state: no revision/CAS, but the
    /// project file is saved so a later CLI/TUI opens there.
    pub(super) fn playhead_set(&mut self, at: Seconds) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.session.set_playhead(secs_f64(&at));
        self.ownership.anchor_owner = self.ownership.client;
        self.save_project_or_poison()?;
        let at = self.session.project().playhead;
        self.events.push(Event::Playhead { at });
        Ok(Reply::Playhead(PlayheadReply {
            revision: self.session.revision(),
            depth: self.session.depth() as u64,
            at,
        }))
    }
}
