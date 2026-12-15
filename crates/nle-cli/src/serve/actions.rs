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
        reject_explicit_paste_ids(actions)?;
        self.check_register_actions(actions)?;
        let anchor = self.anchor(from);
        let preview = match actions {
            [action] => self.session.preview(action, secs_f64(&anchor)),
            _ => self.session.preview_actions(actions, secs_f64(&anchor)),
        }
        .map_err(edit_rpc)?;
        let playhead = preview
            .outcome
            .playhead
            .map(|frame| self.frame_seconds(frame))
            .transpose()?;
        let mut outcome = self.wire_outcome(preview.outcome, self.session.revision(), playhead);
        outcome.diff = Some(preview.diff);
        outcome.warnings = preview.warnings;
        outcome.anchor = Some(anchor);
        Ok(Reply::Preview(Preview { outcome }))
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
        reject_explicit_paste_ids(actions)?;
        self.check_register_actions(actions)?;

        // Match the TUI's media-frame policy on the base video track: an edit
        // that moves material under the playhead keeps the same source frame,
        // falling back to the seam when the clip disappears.
        let before = self.session.project().playhead;
        let current = secs_f64(&before);
        let track = self.active_track();
        let anchor = playhead::edit_anchor(self.session.project(), current, track);

        let anchor_at = self.anchor(from);
        let before_project = self.session.project().clone();
        let batch = self
            .session
            .apply_actions(actions, secs_f64(&anchor_at))
            .map_err(edit_rpc)?;
        let mut outcome = batch.outcome;
        let warnings = batch.warnings;
        if !warnings.is_empty() {
            outcome.desc = format!("{} — {}", outcome.desc, warnings.join("; "));
        }

        // One landing rule for every front-end (the TUI's extend mode adds
        // its commit-target exception): a single action follows the media
        // frame; a batch lands on its last explicit frame or clamps.
        let explicit = outcome.playhead.is_some();
        let target = playhead::land_batch(
            self.session.project(),
            current,
            track,
            anchor,
            actions,
            &outcome,
        );
        let playhead = target.and_then(|at| {
            self.session.set_playhead(at);
            let now = self.session.project().playhead;
            (explicit || now != before).then_some(now)
        });

        self.save_or_poison(outcome.changed, playhead.is_some())?;
        if playhead.is_some() {
            self.ownership.anchor_owner = self.ownership.client;
        }

        let revision = self.session.revision();
        self.note_register_actions(actions);
        if outcome.changed {
            self.events.push(Event::ProjectChanged { revision });
        }
        if let Some(at) = playhead {
            self.events.push(Event::Playhead { at });
        }
        let after = self.session.project().clone();
        let mut wire = self.wire_outcome(outcome, revision, playhead);
        wire.diff = Some(before_project.diff(&after));
        wire.warnings = warnings;
        wire.created = created_segment_ids(&before_project, &after);
        wire.anchor = Some(anchor_at);
        Ok(Reply::Outcome(wire))
    }
}

impl ServeHandler {
    /// Register ownership inside one action list: a paste that reads the
    /// register must run before any yank in the same batch, or belong to the
    /// client that filled it. A self-contained `[Yank, Paste]` batch is
    /// therefore allowed; a paste after a yank still reads the old register.
    pub(super) fn check_register_actions<'a>(
        &self,
        actions: impl IntoIterator<Item = &'a Action>,
    ) -> Result<(), RpcError> {
        let mut yanked = false;
        for action in actions {
            match action {
                Action::Yank { .. } | Action::YankRange { .. } => yanked = true,
                Action::Paste { segment: None, .. } | Action::PasteRange { .. } if !yanked => {
                    self.require_register_owner()?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// A batch that filled the register belongs to this client, whatever the
    /// register held before it.
    pub(super) fn note_register_actions<'a>(
        &mut self,
        actions: impl IntoIterator<Item = &'a Action>,
    ) {
        if actions
            .into_iter()
            .any(|action| matches!(action, Action::Yank { .. } | Action::YankRange { .. }))
        {
            self.ownership.register_owner = self.ownership.client;
        }
    }
}

/// A wire paste names media by payload; the project assigns segment ids.
/// Only the `0` sentinel asks for one, so a hard-coded id is a typed refusal
/// naming the field instead of a silently ignored value. Internal explicit
/// pastes (the CLI's scratch, fixtures) keep their ids and bypass this.
pub(super) fn reject_explicit_paste_ids<'a>(
    actions: impl IntoIterator<Item = &'a Action>,
) -> Result<(), RpcError> {
    for action in actions {
        if let Action::Paste {
            segment: Some(nle_core::timeline::Segment::Clip(clip)),
            ..
        } = action
            && clip.id != 0
        {
            return Err(RpcError::invalid_params_kind(
                "paste_explicit_id",
                format!(
                    "explicit paste clip id {} is not assignable — send 0 and read created",
                    clip.id
                ),
            ));
        }
    }
    Ok(())
}

/// New segment ids on the active sequence, in timeline order. Apply reports
/// them so an agent need not re-read `project.show` to learn a paste's clip.
pub(super) fn created_segment_ids(
    before: &nle_core::Project,
    after: &nle_core::Project,
) -> Vec<u32> {
    let active = after.active_id();
    let Some(sequence) = after.sequence(active) else {
        return Vec::new();
    };
    let mut old = Vec::new();
    if let Some(before) = before.sequence(active) {
        for track in &before.timeline.tracks {
            old.extend(track.segments.iter().filter_map(segment_id));
        }
    }
    sequence
        .timeline
        .tracks
        .iter()
        .flat_map(|track| track.segments.iter())
        .filter_map(segment_id)
        .filter(|id| !old.contains(id))
        .collect()
}

fn segment_id(segment: &nle_core::timeline::Segment) -> Option<u32> {
    match segment {
        nle_core::timeline::Segment::Clip(clip) => Some(clip.id),
        nle_core::timeline::Segment::Transition(transition) => Some(transition.id),
        nle_core::timeline::Segment::Text(text) => Some(text.id),
        nle_core::timeline::Segment::Gap(_) => None,
    }
}

pub(super) fn edit_rpc(error: EditError) -> RpcError {
    let kind = match &error {
        EditError::NothingToUndo | EditError::NothingToRedo => {
            return RpcError::invalid_request(error.to_string());
        }
        EditError::History(_) => return RpcError::internal(error.to_string()),
        EditError::ClipNotFound(_) => "clip_not_found",
        EditError::TrackNotFound(_) => "track_not_found",
        EditError::SegmentNotFound(_) => "segment_not_found",
        EditError::Transition => "transition",
        EditError::PasteTransition => "paste_transition",
        EditError::SplitTransition => "split_transition",
        EditError::PasteOrphanTransition => "paste_orphan_transition",
        EditError::OverwriteBlend(_) => "overwrite_blend",
        EditError::RangeTransition => "range_transition",
        EditError::NoTransition(_) => "no_transition",
        EditError::NoClipSide => "no_clip_side",
        EditError::TransitionOnlySpan => "transition_only_span",
        EditError::BlendNoHandle { .. } => "blend_no_handle",
        EditError::RegisterEmpty => "register_empty",
        EditError::EmptyBatch => "empty_batch",
        EditError::BatchUndoRedo => "batch_undo_redo",
        EditError::NoSegment => "no_segment",
        EditError::NoClip => "no_clip",
        EditError::NoGap => "no_gap",
        EditError::SpeedBlend { .. } => "speed_blend",
        EditError::TooLong(_) => "too_long",
        EditError::TooShort => "too_short",
        EditError::BadSpeed(_) => "bad_speed",
        EditError::InvalidSegment(_) => "invalid_segment",
        EditError::EffectsNeedVideo | EditError::TransitionsNeedVideo => "effects_need_video",
        EditError::InvalidEffect(_) => "invalid_effect",
        EditError::NoEffects(_)
        | EditError::EffectNotFound(..)
        | EditError::DuplicateEffect(..) => "effect",
        EditError::BeyondAsset { .. } => "beyond_asset",
        EditError::BeforeAsset { .. } => "before_asset",
        EditError::RegisterForeign(_) => "register_foreign",
        EditError::RangeRegister => "range_register",
        EditError::LastVideoTrack => "last_video_track",
        EditError::TrimEdgeOutside { .. } => "trim_edge_outside",
        EditError::TrimWouldConsume { .. } => "trim_would_consume",
        _ => "edit_refused",
    };
    RpcError::invalid_params_kind(kind, error.to_string())
}
