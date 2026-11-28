use nle_core::{
    Outcome as ActionOutcome, Seconds, frame_to_seconds_nearest, frames_to_seconds, secs_f64,
};
use nle_protocol::{Event, Outcome as WireOutcome, PlayheadReply, Reply, RpcError};

use super::ServeHandler;

impl ServeHandler {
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

    pub(super) fn ensure_writable(&self) -> Result<(), RpcError> {
        match &self.poisoned {
            Some(reason) => Err(RpcError::internal(format!(
                "server is read-only after a failure: {reason}"
            ))),
            None => Ok(()),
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
        }
    }

    /// The undo anchor: the request's `from`, or the shared playhead.
    pub(super) fn anchor_seconds(&self, from: Option<Seconds>) -> f64 {
        from.map(|t| secs_f64(&t))
            .unwrap_or_else(|| secs_f64(&self.session.project().playhead))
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

    /// Like [`Self::frame_seconds`], but an unrepresentable frame lands on the
    /// nearest expressible whole second instead of failing. The write path
    /// uses this: by the time the reply playhead is known the session has
    /// already been mutated and its revision bumped, so an error there would
    /// leave the model and the reply disagreeing.
    pub(super) fn frame_seconds_nearest(&self, frame: i64) -> Seconds {
        match self.frame_seconds(frame) {
            Ok(at) => at,
            Err(_) => {
                let project = self.session.project();
                match project.fps.as_ref() {
                    Some(fps) => frame_to_seconds_nearest(frame, *fps)
                        .clamp(Seconds::from_integer(0), project.last_frame()),
                    None => Seconds::from_integer(frame),
                }
            }
        }
    }

    /// Move the shared cursor. Session state: no revision/CAS, but the
    /// project file is saved so a later CLI/TUI opens there.
    pub(super) fn playhead_set(&mut self, at: Seconds) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.session.set_playhead(secs_f64(&at));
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
