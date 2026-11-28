use nle_core::{Action, EditError, Seconds, TrackKind, secs_f64};
use nle_protocol::{Event, Preview, Reply, RpcError};

use crate::session::playhead;

use super::ServeHandler;

impl ServeHandler {
    /// The base video track is the protocol's active track for playhead
    /// anchoring; the TUI passes the user's active track instead.
    pub(super) fn active_track(&self) -> usize {
        self.session
            .project()
            .timeline
            .tracks
            .iter()
            .position(|track| track.kind == TrackKind::Video)
            .unwrap_or(0)
    }

    pub(super) fn edl(&self, track: Option<usize>) -> Result<Reply, RpcError> {
        let text = match track {
            Some(ti) => {
                if self.session.project().timeline.track(ti).is_none() {
                    return Err(RpcError::invalid_params(format!(
                        "no track {ti} (the protocol uses 0-based tracks)"
                    )));
                }
                crate::preview::build_edl(self.session.project(), self.session.path(), ti)
            }
            None => {
                crate::preview::build_composite_edl(self.session.project(), self.session.path())
            }
        }
        .map_err(|e| RpcError::internal(format!("EDL: {e}")))?;
        Ok(Reply::Edl(text))
    }

    /// Run actions against a copy. `Session::preview_actions` clones the
    /// history so an undo/redo preview is real, and the register so a preview
    /// yank cannot touch the live clipboard. Nothing is saved and no events
    /// are queued.
    pub(super) fn preview(
        &mut self,
        base_revision: u64,
        actions: &[Action],
        from: Option<Seconds>,
    ) -> Result<Reply, RpcError> {
        self.check_revision(base_revision)?;
        let from = self.anchor_seconds(from);
        let preview = match actions {
            [action] => self.session.preview(action, from),
            _ => self.session.preview_actions(actions, from),
        }
        .map_err(edit_rpc)?;
        let playhead = preview
            .outcome
            .playhead
            .map(|frame| self.frame_seconds(frame))
            .transpose()?;
        let outcome = self.wire_outcome(preview.outcome, self.session.revision(), playhead);
        Ok(Reply::Preview(Preview {
            outcome,
            diff: preview.diff,
            warnings: preview.warnings,
        }))
    }

    /// The only action mutation path: CAS, edit, playhead, save, events.
    pub(super) fn apply(
        &mut self,
        base_revision: u64,
        actions: &[Action],
        from: Option<Seconds>,
    ) -> Result<Reply, RpcError> {
        self.ensure_writable()?;
        self.check_revision(base_revision)?;

        // Match the TUI's media-frame policy on the base video track: an edit
        // that moves material under the playhead keeps the same source frame,
        // falling back to the seam when the clip disappears.
        let before = self.session.project().playhead;
        let current = secs_f64(&before);
        let track = self.active_track();
        let anchor = playhead::edit_anchor(self.session.project(), current, track);

        let batch = self
            .session
            .apply_actions(actions, self.anchor_seconds(from))
            .map_err(edit_rpc)?;
        let mut outcome = batch.outcome;
        if !batch.warnings.is_empty() {
            outcome.desc = format!("{} — {}", outcome.desc, batch.warnings.join("; "));
        }

        // A single action keeps the media-frame reanchor policy. A batch has
        // no one edge to follow, so it lands on its last explicit playhead or
        // clamps the cursor into the new length.
        let single = (actions.len() == 1).then(|| &actions[0]);
        // An explicit frame is always reported; a re-anchored or clamped
        // cursor only when it actually moved (a split reports no playhead).
        let explicit = outcome.playhead.is_some();
        let target = if let Some(action) = single {
            // One policy for every front-end: the TUI, this server and the CLI.
            playhead::land(
                self.session.project(),
                current,
                track,
                anchor,
                action,
                &outcome,
            )
        } else if let Some(frame) = outcome.playhead {
            // A batch has no one edge to follow: its last explicit playhead.
            // An extreme rate can make that frame unrepresentable; land on the
            // nearest expressible bound instead of failing after the session
            // was mutated (its revision is bumped and saved by then).
            Some(secs_f64(&self.frame_seconds_nearest(frame)))
        } else if outcome.changed {
            Some(current.clamp(0.0, secs_f64(&self.session.project().last_frame())))
        } else {
            None
        };
        let playhead = target.and_then(|at| {
            self.session.set_playhead(at);
            let now = self.session.project().playhead;
            (explicit || now != before).then_some(now)
        });

        self.save_or_poison(outcome.changed, playhead.is_some())?;

        let revision = self.session.revision();
        if outcome.changed {
            self.events.push(Event::ProjectChanged { revision });
        }
        if let Some(at) = playhead {
            self.events.push(Event::Playhead { at });
        }
        Ok(Reply::Outcome(
            self.wire_outcome(outcome, revision, playhead),
        ))
    }
}

pub(super) fn edit_rpc(error: EditError) -> RpcError {
    match &error {
        EditError::NothingToUndo | EditError::NothingToRedo => {
            RpcError::invalid_request(error.to_string())
        }
        EditError::History(_) => RpcError::internal(error.to_string()),
        _ => RpcError::invalid_params(error.to_string()),
    }
}
