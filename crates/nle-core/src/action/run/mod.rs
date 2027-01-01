//! The action executor: one pure `match` from [`Action`] to a model edit.
//!
//! Kept apart from the catalog in [`super`] so the dispatch and the sync
//! planner (a child module) can grow without the DTO growing with them.

use crate::edit::{self, EditError, History};
use crate::extend;
use crate::project::Project;
use crate::time::{Seconds, format_seconds, frame_of, secs_f64};
use crate::timeline::{Segment, TextSegment, TrackKind, TransitionSource};

mod adjustment;
mod annotations;
mod effect;
mod linked;
#[cfg(test)]
pub(crate) use linked::restore_removed_transitions;
mod ops;
mod replace;
mod sync;
mod text;
mod tracks;
mod transition;

use super::{Action, GapLen, Outcome, Register, Target, TrimTarget};
use ops::{arm, delete_batch, resolve_track, segment_at, yank_desc};
use sync::{apply_synced, plan_sync};
pub use tracks::track_label;
use tracks::{purge_stumps, track_mute, track_rm, track_sync};

/// Run `action`, recording undo history when it edits the timeline.
/// `from` is the timeline position the action is initiated from (the TUI
/// passes the playhead — or the armed edge in extend mode — so undo
/// returns there).
pub fn run_action(
    project: &mut Project,
    history: &mut History,
    register: &mut Option<Register>,
    action: &Action,
    from: f64,
) -> Result<Outcome, EditError> {
    if let Some(result) = run_range_actions(project, history, register, action, from) {
        return result;
    }
    if let Some(result) = run_track_actions(project, history, action, from) {
        return result;
    }
    if let Some(result) = run_annotation_actions(project, history, action, from) {
        return result;
    }
    match action {
        Action::TrimIn {
            track,
            at,
            ripple,
            target,
        } => run_trim(project, history, *track, *at, false, *ripple, *target, from),
        Action::TrimOut {
            track,
            at,
            ripple,
            target,
        } => run_trim(project, history, *track, *at, true, *ripple, *target, from),
        Action::Split { track, at } => run_split(project, history, Some(*track), *at, from),
        Action::SplitAll { at } => run_split(project, history, None, *at, from),
        Action::Transition {
            track,
            at,
            kind,
            len,
        } => transition::run(project, history, *track, *at, *kind, *len, from),
        Action::AddEffect {
            track,
            clip,
            effect,
            index,
        } => effect::add(project, history, *track, *clip, effect, *index, from),
        Action::EffectKey {
            track,
            clip,
            at,
            params,
            ease,
        } => effect::effect_key(project, history, *track, *clip, *at, params, *ease, from),
        Action::RemoveEffect { track, clip, index } => {
            effect::remove(project, history, *track, *clip, *index, from)
        }
        Action::ClearEffects { track, clip } => {
            effect::clear(project, history, *track, *clip, from)
        }
        Action::Paste { .. } => run_paste(project, history, register, action, from),
        Action::AddLinked {
            track,
            audio_track,
            at,
            video,
            audio,
        } => {
            let args = linked::AddLinkedArgs {
                track: *track,
                audio_track: *audio_track,
                at: *at,
                video,
                audio,
            };
            apply_adopting_format(
                project,
                history,
                *track,
                std::slice::from_ref(video),
                from,
                |project| {
                    let plan = linked::add_linked_plan(project, args)?;
                    linked::plan_batch(project, plan)
                },
            )
        }
        Action::Link { clips } => linked::link(project, history, clips, from),
        Action::Unlink { clip } => linked::unlink(project, history, *clip, from),
        // Grouped arms are dispatched by the helpers above; listing them keeps
        // this match exhaustive so a new Action variant is a compile error.
        Action::Delete { .. }
        | Action::Yank { .. }
        | Action::DeleteRange { .. }
        | Action::YankRange { .. }
        | Action::PasteRange { .. } => unreachable!("dispatched by run_range_actions"),
        Action::InsertGap { .. }
        | Action::SetSpeed { .. }
        | Action::Extend { .. }
        | Action::PurgeStumps { .. }
        | Action::TrackAdd { .. }
        | Action::TrackMute { .. }
        | Action::TrackSync { .. }
        | Action::TrackRm { .. }
        | Action::AssetRm { .. } => unreachable!("dispatched by run_track_actions"),
        Action::AnnotationAdd { .. }
        | Action::AnnotationAddAt { .. }
        | Action::AnnotationAddSequence { .. }
        | Action::AnnotationRetitle { .. }
        | Action::AnnotationRemove { .. }
        | Action::AnnotationResolve { .. }
        | Action::AddText { .. }
        | Action::SetText { .. }
        | Action::AddAdjustment { .. }
        | Action::AnnotationRetarget { .. }
        | Action::ReplaceRange { .. }
        | Action::Undo
        | Action::Redo => unreachable!("dispatched by run_annotation_actions"),
    }
}

fn run_range_actions(
    project: &mut Project,
    history: &mut History,
    register: &mut Option<Register>,
    action: &Action,
    from: f64,
) -> Option<Result<Outcome, EditError>> {
    if !matches!(
        action,
        Action::Delete { .. }
            | Action::Yank { .. }
            | Action::DeleteRange { .. }
            | Action::YankRange { .. }
            | Action::PasteRange { .. }
    ) {
        return None;
    }
    let result = (|| -> Result<Outcome, EditError> {
        match action {
            Action::Delete {
                track,
                target,
                ripple,
            } => {
                let ti = resolve_track(project, *track, *target)?;
                if let Some(plan) = linked::delete_plan(project, ti, *target, *ripple)? {
                    return linked::apply_plan(project, history, plan, from);
                }
                let batch = delete_batch(project, ti, *target, *ripple)?;
                apply_synced(project, history, ti, batch, from)
            }
            Action::Yank { track, target } => {
                let ti = resolve_track(project, *track, *target)?;
                let seg = segment_at(project, ti, *target)?;
                let desc = yank_desc(project, &seg);
                // Keep the asset's identity with it: ids don't survive a
                // rebuilt project, paths do.
                *register = Some(Register::of(project, seg));
                Ok(Outcome {
                    desc,
                    changed: false,
                    playhead: None,
                })
            }
            Action::DeleteRange {
                track,
                start,
                end,
                ripple,
            } => {
                let range_start = project.timeline.track(*track).map(|tr| tr.start_of(*start));
                let mut out = if let Some(plan) =
                    linked::delete_range_plan(project, *track, *start, *end, *ripple)?
                {
                    linked::apply_plan(project, history, plan, from)?
                } else {
                    let batch = edit::delete_range_on(project, *track, *start, *end, *ripple)?;
                    apply_synced(project, history, *track, batch, from)?
                };
                // Only an Extract lands on the range start: it closed the span, so
                // the survivors meet there. A Lift keeps the timeline length and
                // the playhead's offset inside the same-length gap, so it reports
                // no landing at all — a no-op (an isolated gap lifted) included.
                if *ripple
                    && out.changed
                    && let Some(at) = range_start
                {
                    out.playhead = Some(frame_of(project.fps.as_ref(), secs_f64(&at)));
                }
                Ok(out)
            }
            Action::YankRange { track, start, end } => {
                let tr = project
                    .timeline
                    .track(*track)
                    .ok_or(EditError::TrackNotFound(*track))?;
                // Name the offending index (both range ops share the rule): an
                // out-of-range end must not blame a valid start.
                if let Some(index) = [*end, *start]
                    .into_iter()
                    .find(|index| *index >= tr.segments.len())
                {
                    return Err(EditError::SegmentNotFound(index));
                }
                if start > end {
                    return Err(EditError::SegmentNotFound(*start));
                }
                let segments = tr.segments[*start..=*end].to_vec();
                *register = Some(Register::of_range(project, &segments));
                Ok(Outcome {
                    desc: format!("yanked {} segment(s)", segments.len()),
                    changed: false,
                    playhead: None,
                })
            }
            Action::PasteRange { track, at } => {
                let register = register.as_ref().ok_or(EditError::RegisterEmpty)?;
                if register.entries.is_empty() {
                    return Err(EditError::RegisterEmpty);
                }
                let segments = register.resolve_range(project)?;
                for segment in &segments {
                    validate_paste_segment(project, *track, segment)?;
                }
                // Range pastes share the paste rule: the first inserted video clip
                // fills a rate/canvas-less sequence before the landing frame is
                // read and before the batch is clamped/recorded.
                let mut out =
                    apply_adopting_format(project, history, *track, &segments, from, |project| {
                        let mut batch = edit::insert_segments_on(project, *track, *at, &segments)?;
                        let plan = plan_sync(project, *track, &batch)?;
                        if let Some(reason) = plan.skipped {
                            batch.desc.push_str(&format!(" — sync skipped: {reason}"));
                        }
                        batch.ops.extend(plan.ops);
                        Ok((batch, plan.shift))
                    })?;
                if out.changed {
                    out.playhead = Some(frame_of(project.fps.as_ref(), *at));
                }
                Ok(out)
            }
            _ => unreachable!("matched the guard above"),
        }
    })();
    Some(result)
}

fn run_track_actions(
    project: &mut Project,
    history: &mut History,
    action: &Action,
    from: f64,
) -> Option<Result<Outcome, EditError>> {
    if !matches!(
        action,
        Action::InsertGap { .. }
            | Action::SetSpeed { .. }
            | Action::Extend { .. }
            | Action::PurgeStumps { .. }
            | Action::TrackAdd { .. }
            | Action::TrackMute { .. }
            | Action::TrackSync { .. }
            | Action::TrackRm { .. }
            | Action::AssetRm { .. }
    ) {
        return None;
    }
    let result = (|| -> Result<Outcome, EditError> {
        match action {
            Action::InsertGap { track, at, len } => {
                let frames = match len {
                    GapLen::Frames(n) => *n,
                    GapLen::Seconds(s) => {
                        let fps = project.fps.ok_or(EditError::NoFps)?;
                        (s * secs_f64(&fps)).round() as i64
                    }
                };
                let batch = edit::insert_gap_on(project, *track, *at, frames)?;
                apply_synced(project, history, *track, batch, from)
            }
            Action::SetSpeed { track, clip, rate } => {
                // Clip ids are unique across tracks, so a clip-addressed action
                // finds its own track — same as delete/yank/extend (`--track` is
                // the default for position-addressed targets, not a constraint).
                if let Some(plan) = linked::speed_plan(project, *clip, *rate)? {
                    return linked::apply_plan(project, history, plan, from);
                }
                let ti = resolve_track(project, *track, Target::Clip(*clip))?;
                let batch = edit::set_speed_on(project, ti, *clip, *rate)?;
                // The current rate builds no ops: report it as unchanged instead
                // of persisting and reanchoring a project that did not move.
                if batch.ops.is_empty() {
                    return Ok(Outcome {
                        desc: batch.desc,
                        changed: false,
                        playhead: None,
                    });
                }
                apply_synced(project, history, ti, batch, from)
            }
            Action::Extend {
                track,
                target,
                edge,
                to,
                ripple,
            } => {
                if let Some(plan) =
                    linked::extend_plan(project, *track, *target, *edge, *to, *ripple)?
                {
                    return linked::apply_plan(project, history, plan, from);
                }
                let ti = resolve_track(project, *track, *target)?;
                let armed = arm(project, ti, *target, *edge)?;
                let edge_pos =
                    extend::armed_edge(project, &armed, ti).map_err(EditError::Extend)?;
                let kind = extend::plan_commit(project, &armed, edge_pos, *to, ti)
                    .map_err(EditError::Extend)?;
                let batch = extend::commit_batch(project, *to, &armed, kind, *ripple, ti)?;
                // Undo attribution comes from the caller's `from`: extend mode
                // passes the armed edge while CLI/serve pass the stored cursor.
                apply_synced(project, history, ti, batch, from)
            }
            Action::PurgeStumps { track } => purge_stumps(project, history, *track, from),
            Action::TrackAdd { kind } => {
                let playhead = frame_of(project.fps.as_ref(), from);
                let desc = history.edit_tracks(project, playhead, |p| {
                    let idx = p.timeline.add_track(*kind);
                    Ok(format!("added track {}", track_label(p, idx)))
                })?;
                Ok(Outcome {
                    desc,
                    changed: true,
                    playhead: None,
                })
            }
            Action::TrackMute { track } => track_mute(project, history, *track, from),
            Action::TrackSync { track, sync } => track_sync(project, history, *track, *sync, from),
            Action::TrackRm { track } => track_rm(project, history, *track, from),
            Action::AssetRm { id } => {
                let playhead = frame_of(project.fps.as_ref(), from);
                let desc = history.remove_asset(project, *id, playhead)?;
                Ok(Outcome {
                    desc,
                    changed: true,
                    playhead: None,
                })
            }
            _ => unreachable!("matched the guard above"),
        }
    })();
    Some(result)
}

fn run_annotation_actions(
    project: &mut Project,
    history: &mut History,
    action: &Action,
    from: f64,
) -> Option<Result<Outcome, EditError>> {
    if !matches!(
        action,
        Action::AnnotationAdd { .. }
            | Action::AnnotationAddAt { .. }
            | Action::AnnotationAddSequence { .. }
            | Action::AnnotationRetitle { .. }
            | Action::AnnotationRemove { .. }
            | Action::AnnotationResolve { .. }
            | Action::AddText { .. }
            | Action::SetText { .. }
            | Action::AddAdjustment { .. }
            | Action::AnnotationRetarget { .. }
            | Action::ReplaceRange { .. }
            | Action::Undo
            | Action::Redo
    ) {
        return None;
    }
    let result = (|| -> Result<Outcome, EditError> {
        match action {
            Action::AnnotationAdd { anchor, kind } => {
                annotations::add(project, history, anchor, kind, from)
            }
            Action::AnnotationAddAt {
                track,
                at,
                to,
                kind,
            } => annotations::add_at(project, history, *track, *at, *to, kind, from),
            Action::AnnotationAddSequence { at, kind } => {
                annotations::add_sequence(project, history, *at, kind, from)
            }
            Action::AnnotationRetitle { id, text } => {
                annotations::retitle(project, history, *id, text, from)
            }
            Action::AnnotationRemove { id } => annotations::remove(project, history, *id, from),
            Action::AnnotationResolve { id } => annotations::resolve(project, history, *id, from),
            Action::AddText { .. } | Action::SetText { .. } => {
                text::run(project, history, action, from)
            }
            Action::AddAdjustment { track, at, len } => {
                adjustment::add(project, history, *track, *at, *len, from)
            }
            Action::AnnotationRetarget { id, anchor } => {
                replace::retarget(project, history, *id, anchor, from)
            }
            Action::ReplaceRange {
                track,
                start,
                end,
                segments,
            } => replace::run(project, history, *track, *start, *end, segments, from),
            Action::Undo => {
                let o = history.undo(project)?;
                Ok(Outcome {
                    desc: format!("undo: {}", o.desc),
                    changed: true,
                    playhead: Some(o.playhead),
                })
            }
            Action::Redo => {
                let o = history.redo(project)?;
                Ok(Outcome {
                    desc: format!("redo: {}", o.desc),
                    changed: true,
                    playhead: Some(o.playhead),
                })
            }
            _ => unreachable!("matched the guard above"),
        }
    })();
    Some(result)
}

/// The `Paste` action: resolve the payload (explicit wire segment or the
/// register), validate it, then build and apply the batch under the target
/// sequence's adopted rate.
fn run_paste(
    project: &mut Project,
    history: &mut History,
    register: &mut Option<Register>,
    action: &Action,
    from: f64,
) -> Result<Outcome, EditError> {
    let Action::Paste {
        track,
        at,
        ripple,
        segment,
    } = action
    else {
        unreachable!("run_paste is only called for Action::Paste")
    };
    let track = *track;
    let at = *at;
    let ripple = *ripple;
    let explicit_wire = segment.is_some();
    let seg = match segment {
        Some(s) => s.clone(),
        None => register
            .as_ref()
            .ok_or(EditError::RegisterEmpty)?
            .resolve(project)?,
    };
    // An explicit segment arrives from the wire (and a register from
    // persisted state): reject a hostile rate or asset before a model
    // call can panic or clamp it away.
    validate_paste_segment(project, track, &seg)?;
    // A pool/register paste is the TUI's insert path: when the target
    // sequence has no grid or canvas, the inserted video clip supplies them
    // (an audio-track insert or a gap does not). Adopt before the edit so the
    // batch, the clamp and the history snapshot all use the same grid; a
    // refused paste restores the old settings.
    apply_adopting_format(
        project,
        history,
        track,
        std::slice::from_ref(&seg),
        from,
        |project| {
            let mut batch = if ripple {
                if explicit_wire {
                    edit::paste_ripple_on_explicit(project, track, &seg, at)?
                } else {
                    edit::paste_ripple_on(project, track, &seg, at)?
                }
            } else if explicit_wire {
                edit::paste_on_explicit(project, track, &seg, at)?
            } else {
                edit::paste_on(project, track, &seg, at)?
            };
            // The base video track is the master sequence: the other tracks
            // take the *clamped* base growth (a paste past EOF, or one
            // dropped as sub-frame, must not ripple its nominal length).
            // Overwrite paste inside the timeline changes no length, so its
            // sync plan stays empty; an append at/past the end grows and
            // ripples like a ripple paste. When an overwrite straddles the
            // old end, the extra time lands at that old end — the edit's
            // planned structural shift carries the real boundary.
            let plan = plan_sync(project, track, &batch)?;
            if let Some(reason) = plan.skipped {
                batch.desc.push_str(&format!(" — sync skipped: {reason}"));
            }
            batch.ops.extend(plan.ops);
            Ok((batch, plan.shift))
        },
    )
}

/// Cut one track (`Some(track)`) or every track's clip (`None`).
fn run_split(
    project: &mut Project,
    history: &mut History,
    track: Option<usize>,
    at: f64,
    from: f64,
) -> Result<Outcome, EditError> {
    let Some(track) = track else {
        let batch = edit::split_all(project, at)?;
        if let Some(plan) = linked::fix_split_all(project, batch.clone())? {
            return linked::apply_plan(project, history, plan, from);
        }
        return apply(project, history, batch, from);
    };
    if let Some(plan) = linked::split_plan(project, track, at, from)? {
        return linked::apply_plan(project, history, plan, from);
    }
    let batch = edit::split_on(project, track, at)?;
    apply(project, history, batch, from)
}

/// Plan a trim and apply it; the edit's [`edit::SyncPlan`] rides its batch.
#[allow(clippy::too_many_arguments)]
fn run_trim(
    project: &mut Project,
    history: &mut History,
    track: usize,
    at: f64,
    out: bool,
    ripple: bool,
    target: Option<TrimTarget>,
    from: f64,
) -> Result<Outcome, EditError> {
    if let Some(plan) = linked::trim_plan(project, track, at, out, ripple, target)? {
        return linked::apply_plan(project, history, plan, from);
    }
    let (ti, batch) = trim(project, track, at, out, ripple, target)?;
    apply_synced(project, history, ti, batch, from)
}

/// Resolve a trim's optional stable addressee into `(track, plan)`.
/// `--clip` finds the clip's own track (ids are unique across tracks);
/// `--seg` stays on the action's track. The positional form keeps the
/// raw-position rule in `edit::trim_at_on`.
fn trim(
    project: &Project,
    track: usize,
    at: f64,
    out: bool,
    ripple: bool,
    target: Option<TrimTarget>,
) -> Result<(usize, edit::Batch), EditError> {
    match target {
        None => Ok((track, edit::trim_at_on(project, track, at, out, ripple)?)),
        Some(TrimTarget::Clip(id)) => {
            let ti = resolve_track(project, track, Target::Clip(id))?;
            let index = project
                .timeline
                .track(ti)
                .and_then(|t| t.clip_or_text_index(id))
                .ok_or(EditError::ClipNotFound(id))?;
            Ok((
                ti,
                edit::trim_segment_on(project, ti, index, at, out, ripple)?,
            ))
        }
        Some(TrimTarget::Segment(index)) => Ok((
            track,
            edit::trim_segment_on(project, track, index, at, out, ripple)?,
        )),
    }
}

/// Check a segment supplied by the wire (or a persisted register) against the
/// model's invariants *before* any duration arithmetic. The clip duration
/// divides by speed, so a zero rate from an explicit `Segment::Clip` used to
/// panic inside `Clip::duration` and poison the serve session.
pub(super) fn validate_paste_segment(
    project: &Project,
    track: usize,
    segment: &Segment,
) -> Result<(), EditError> {
    let kind = project
        .timeline
        .track(track)
        .ok_or(EditError::TrackNotFound(track))?
        .kind;
    match segment {
        Segment::Gap(gap) => {
            if gap.duration <= Seconds::from_integer(0) {
                return Err(EditError::InvalidSegment(
                    "a gap needs a positive duration".to_string(),
                ));
            }
        }
        Segment::Clip(clip) => {
            if clip.speed <= Seconds::from_integer(0) {
                return Err(EditError::BadSpeed(format_seconds(&clip.speed)));
            }
            // The rate is positive now, so this division is safe. `None` means
            // the exact rational cannot represent the duration.
            if clip.checked_duration().is_none() {
                return Err(EditError::InvalidSegment(
                    "the clip's duration overflows the time grid".to_string(),
                ));
            }
            let asset = project
                .asset(clip.asset)
                .ok_or(crate::project::ProjectError::AssetNotFound(clip.asset))?;
            if let Some(reason) = asset.wrong_kind(kind) {
                return Err(crate::project::ProjectError::Asset(clip.asset, reason).into());
            }
            let mut kinds = std::collections::HashSet::new();
            for effect in &clip.effects {
                if let Some(why) = effect.validation_error() {
                    return Err(EditError::InvalidEffect(why));
                }
                if !kinds.insert(effect.kind()) {
                    return Err(EditError::DuplicateEffect(clip.id, effect.kind()));
                }
            }
        }
        Segment::Text(text) => validate_paste_text(project, kind, text)?,
        Segment::Sequence(nested) => {
            edit::validate_nested_payload(project, nested)?;
        }
        Segment::Adjustment(adjustment) => {
            if kind != TrackKind::Video {
                return Err(EditError::AdjustmentNeedsVideo);
            }
            if let Some(why) = adjustment.validation_error() {
                return Err(EditError::InvalidAdjustment(why));
            }
            let mut kinds = std::collections::HashSet::new();
            for effect in &adjustment.effects {
                if let Some(why) = effect.validation_error() {
                    return Err(EditError::InvalidEffect(why));
                }
                if !kinds.insert(effect.kind()) {
                    return Err(EditError::DuplicateEffect(adjustment.id, effect.kind()));
                }
            }
        }
        Segment::Transition(transition) => {
            if kind != TrackKind::Video {
                return Err(EditError::TransitionsNeedVideo);
            }
            if transition.dur <= Seconds::from_integer(0) {
                return Err(EditError::InvalidSegment(
                    "a transition needs a positive duration".to_string(),
                ));
            }
            if transition.a.asset().is_none() && transition.b.asset().is_none() {
                return Err(EditError::InvalidSegment(
                    "a transition needs at least one clip side".to_string(),
                ));
            }
            for side in [&transition.a, &transition.b] {
                if let TransitionSource::Clip {
                    asset,
                    src_in,
                    src_out,
                    effects,
                    ..
                } = side
                {
                    if src_out <= src_in {
                        return Err(EditError::InvalidSegment(
                            "a transition side needs a positive source span".to_string(),
                        ));
                    }
                    let id = *asset;
                    let asset = project
                        .asset(id)
                        .ok_or(crate::project::ProjectError::AssetNotFound(id))?;
                    if let Some(reason) = asset.wrong_kind(TrackKind::Video) {
                        return Err(crate::project::ProjectError::Asset(id, reason).into());
                    }
                    let mut kinds = std::collections::HashSet::new();
                    for effect in effects {
                        if let Some(why) = effect.validation_error() {
                            return Err(EditError::InvalidEffect(why));
                        }
                        if !kinds.insert(effect.kind()) {
                            return Err(EditError::DuplicateEffect(transition.id, effect.kind()));
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Check a wire/persisted text segment's track kind, payload and one-frame
/// minimum duration against the target sequence's frame grid.
fn validate_paste_text(
    project: &Project,
    kind: TrackKind,
    text: &TextSegment,
) -> Result<(), EditError> {
    if kind != TrackKind::Video {
        return Err(EditError::TextNeedsVideo);
    }
    if let Some(why) = text.validation_error() {
        return Err(EditError::InvalidText(why));
    }
    if let Some(fps) = project.fps
        && fps > Seconds::from_integer(0)
        && text.duration < Seconds::from_integer(1) / fps
    {
        return Err(EditError::InvalidText(
            "a text needs at least one frame".to_string(),
        ));
    }
    Ok(())
}

/// Apply a batch as one undo step (the playhead `from` is recorded so
/// undo returns there).
pub(super) fn apply(
    project: &mut Project,
    history: &mut History,
    batch: edit::Batch,
    from: f64,
) -> Result<Outcome, EditError> {
    apply_shifted(project, history, batch, from, None)
}

/// [`apply`] with the structural timeline shift the batch makes, so
/// sequence-level markers follow the same span as synced tracks.
pub(super) fn apply_shifted(
    project: &mut Project,
    history: &mut History,
    batch: edit::Batch,
    from: f64,
    shift: Option<edit::TimelineShift>,
) -> Result<Outcome, EditError> {
    let desc = batch.desc.clone();
    // An empty batch is the model's no-op convention (`set_speed_on` builds
    // one for the current rate): report it as unchanged so the front-end does
    // not persist/reanchor a project that did not move.
    if batch.ops.is_empty() {
        return Ok(Outcome {
            desc,
            changed: false,
            playhead: None,
        });
    }
    let at_frame = frame_of(project.fps.as_ref(), from);
    let changed = history.apply_shifted(project, batch, at_frame, shift)?;
    Ok(Outcome {
        desc,
        changed,
        playhead: None,
    })
}

/// Adopt the inserted material's rate/canvas first, then build and apply the
/// paste.
///
/// The adoption must precede the edit: `History::apply` clamps and snapshots
/// the track, so a clip recorded against a rate-less grid would be clamped
/// again by the next `Document::save`, changing the live timeline outside the
/// undo stack and making undo refuse. `build` takes `&Project` so the caller's
/// batch planner sees the adopted grid too. A refused edit (or batch) restores
/// the previous settings, so a failed paste leaves the sequence unchanged.
fn apply_adopting_format(
    project: &mut Project,
    history: &mut History,
    track: usize,
    segments: &[Segment],
    from: f64,
    build: impl FnOnce(&Project) -> Result<(edit::Batch, Option<edit::TimelineShift>), EditError>,
) -> Result<Outcome, EditError> {
    // Only a sequence with a missing format can adopt; snapshot the fields and
    // recorded history that clamping under a new grid can touch, so a refused
    // or clamped-away edit restores the exact pre-edit state.
    let may_adopt = project.fps.is_none() || project.video.is_none();
    let old_fps = project.fps;
    let previous = may_adopt.then(|| {
        (
            project.fps,
            project.video.clone(),
            project.timeline.tracks.clone(),
            project.annotations.clone(),
            history.clone(),
        )
    });
    let adopted = project.adopt_inserted_format(track, segments)?;
    let mut adoption_warnings = Vec::new();
    if adopted {
        // Bring pre-existing clips onto the adopted grid before History::apply
        // snapshots the before state; otherwise the next save clamps them
        // outside the stack and undo/redo loses its match. Re-anchor/drop
        // annotations those clips held, hold the clamp notes until the edit
        // survives so a restore does not report repairs of the restored
        // project, and move existing history snapshots onto the same grid (or
        // re-baseline if segments drop).
        let before_tracks = project.timeline.tracks.clone();
        adoption_warnings.extend(crate::edit::clamp_project(project));
        adoption_warnings.extend(crate::edit::clamp_annotations(project, &before_tracks));
        if !history.clamp_snapshots(project, old_fps) {
            if let Some((fps, video, tracks, annotations, previous_history)) = previous {
                project.fps = fps;
                project.video = video;
                project.timeline.tracks = tracks;
                project.annotations = annotations;
                *history = previous_history;
            }
            return Err(EditError::History(
                "format adoption could not preserve the in-flight batch history".to_string(),
            ));
        }
    }
    let result = build(project)
        .and_then(|(batch, shift)| apply_shifted(project, history, batch, from, shift));
    let keep_change = result.as_ref().is_ok_and(|outcome| outcome.changed);
    if keep_change {
        history.extend_warnings(adoption_warnings);
    } else if let Some((fps, video, tracks, annotations, previous_history)) = previous {
        let warnings = history.drain_warnings();
        project.fps = fps;
        project.video = video;
        project.timeline.tracks = tracks;
        project.annotations = annotations;
        *history = previous_history;
        history.restore_warnings(warnings);
    }
    result
}
