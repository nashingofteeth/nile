//! The action executor: one pure `match` from [`Action`] to a model edit.
//!
//! Kept apart from the catalog in [`super`] so the dispatch and the sync
//! planner (a child module) can grow without the DTO growing with them.

use crate::edit::{self, EditError, History};
use crate::extend;
use crate::project::Project;
use crate::time::{Seconds, format_seconds, frame_of, secs_f64};
use crate::timeline::{Segment, TrackKind, TransitionSource};

mod annotations;
mod effect;
mod ops;
mod sync;
mod tracks;
mod transition;

use super::{Action, GapLen, Outcome, Register, Target, TrimTarget};
use ops::{arm, delete_batch, delete_span, resolve_track, segment_at, yank_desc};
#[cfg(test)]
pub(crate) use sync::track_shift;
use sync::{apply_synced, apply_synced_with_span, is_base_video_track, next_id_after};
pub use tracks::track_label;
use tracks::{purge_stumps, track_rm};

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
    match action {
        Action::TrimIn {
            track,
            at,
            ripple,
            target,
        } => {
            let (ti, batch) = trim(project, *track, *at, false, *ripple, *target)?;
            apply_synced(project, history, ti, batch, from, Some(*at))
        }
        Action::TrimOut {
            track,
            at,
            ripple,
            target,
        } => {
            let (ti, batch) = trim(project, *track, *at, true, *ripple, *target)?;
            apply_synced(project, history, ti, batch, from, Some(*at))
        }
        Action::Split { track, at } => {
            let batch = edit::split_on(project, *track, *at)?;
            apply(project, history, batch, from)
        }
        Action::InsertGap { track, at, len } => {
            let frames = match len {
                GapLen::Frames(n) => *n,
                GapLen::Seconds(s) => {
                    let fps = project.fps.ok_or(EditError::NoFps)?;
                    (s * secs_f64(&fps)).round() as i64
                }
            };
            let batch = edit::insert_gap_on(project, *track, *at, frames)?;
            apply_synced(project, history, *track, batch, from, Some(*at))
        }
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
        Action::CropKey {
            track,
            clip,
            at,
            x,
            y,
            w,
            h,
            ease,
        } => effect::crop_key(
            project, history, *track, *clip, *at, *x, *y, *w, *h, *ease, from,
        ),
        Action::RemoveEffect { track, clip, index } => {
            effect::remove(project, history, *track, *clip, *index, from)
        }
        Action::ClearEffects { track, clip } => {
            effect::clear(project, history, *track, *clip, from)
        }
        Action::Delete {
            track,
            target,
            ripple,
        } => {
            let ti = resolve_track(project, *track, *target)?;
            let span = delete_span(project, ti, *target)?;
            let batch = delete_batch(project, ti, *target, *ripple)?;
            apply_synced_with_span(project, history, ti, batch, from, None, span)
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
        Action::Paste {
            track,
            at,
            ripple,
            segment,
        } => {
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
            validate_paste_segment(project, *track, &seg)?;
            // A pool/register paste is the TUI's insert path: when the target
            // sequence has no grid, the inserted video clip supplies it (an
            // audio-track insert or a gap does not). Adopt it *before* the
            // edit so the batch, the clamp and the history snapshot all use the
            // same grid; a refused paste restores the old rate.
            let out = apply_adopting_fps(
                project,
                history,
                *track,
                std::slice::from_ref(&seg),
                from,
                |project| {
                    if *ripple {
                        let mut batch = edit::paste_ripple_on(project, *track, &seg, *at)?;
                        // The base video track is the master sequence: inserting
                        // there shifts the other tracks by the inserted span, so a
                        // separate audio/overlay track does not fall out of sync.
                        // Inserts on an overlay/audio track stay local (layering a
                        // clip at 0 must not push the base right).
                        if is_base_video_track(project, *track)
                            && !matches!(seg, Segment::Transition(_))
                        {
                            // The base batch already took ids from the project
                            // counter; start the sync above them so no two tracks
                            // share a split-half id.
                            let mut next = next_id_after(project, &batch)?;
                            batch.ops.extend(edit::ripple_other_tracks(
                                project,
                                *track,
                                *at,
                                seg.duration(),
                                &mut next,
                            )?);
                        }
                        Ok(batch)
                    } else {
                        edit::paste_on(project, *track, &seg, *at)
                    }
                },
            )?;
            Ok(out)
        }
        Action::DeleteRange { track, start, end } => {
            let range_start = project.timeline.track(*track).map(|tr| tr.start_of(*start));
            let batch = edit::delete_range_on(project, *track, *start, *end)?;
            let mut out = apply_synced(project, history, *track, batch, from, None)?;
            if let Some(at) = range_start {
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
            // fills a rate-less sequence before the landing frame is read and
            // before the batch is clamped/recorded.
            let mut out =
                apply_adopting_fps(project, history, *track, &segments, from, |project| {
                    let mut batch = edit::insert_segments_on(project, *track, *at, &segments)?;
                    if is_base_video_track(project, *track) {
                        let dur = segments
                            .iter()
                            .fold(Seconds::from_integer(0), |acc, s| acc + s.duration());
                        // The range insert already took ids from the project counter;
                        // start the sync above them (see the Paste branch).
                        let mut next = next_id_after(project, &batch)?;
                        batch.ops.extend(edit::ripple_other_tracks(
                            project, *track, *at, dur, &mut next,
                        )?);
                    }
                    Ok(batch)
                })?;
            out.playhead = Some(frame_of(project.fps.as_ref(), *at));
            Ok(out)
        }
        Action::SetSpeed { track, clip, rate } => {
            // Clip ids are unique across tracks, so a clip-addressed action
            // finds its own track — same as delete/yank/extend (`--track` is
            // the default for position-addressed targets, not a constraint).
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
            apply_synced(project, history, ti, batch, from, None)
        }
        Action::Extend {
            track,
            target,
            edge,
            to,
            ripple,
        } => {
            let ti = resolve_track(project, *track, *target)?;
            let armed = arm(project, ti, *target, *edge)?;
            let edge_pos = extend::armed_edge(project, &armed, ti).map_err(EditError::Extend)?;
            let kind = extend::plan_commit(project, &armed, edge_pos, *to, ti)
                .map_err(EditError::Extend)?;
            let batch = extend::commit_batch(project, *to, &armed, kind, *ripple, ti)?;
            // Undo attribution: like an extend-mode entry, the edit is
            // made from the edge it moved — undo returns there.
            apply_synced(project, history, ti, batch, edge_pos, Some(edge_pos))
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
        Action::TrackMute { track } => {
            let playhead = frame_of(project.fps.as_ref(), from);
            let desc = history.edit_tracks(project, playhead, |p| {
                let label = track_label(p, *track);
                let t = p
                    .timeline
                    .track_mut(*track)
                    .ok_or(EditError::TrackNotFound(*track))?;
                t.muted = !t.muted;
                let muted = t.muted;
                Ok(format!(
                    "{label} {}",
                    if muted { "muted" } else { "unmuted" }
                ))
            })?;
            Ok(Outcome {
                desc,
                changed: true,
                playhead: None,
            })
        }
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
    }
}

/// Resolve a trim's optional stable addressee into `(track, batch)`.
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
                .and_then(|t| t.clip_index(id))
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
fn validate_paste_segment(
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
                }
            }
        }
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
    let changed = history.apply(project, batch, at_frame)?;
    Ok(Outcome {
        desc,
        changed,
        playhead: None,
    })
}

/// Adopt the inserted material's rate first, then build and apply the paste.
///
/// The adoption must precede the edit: `History::apply` clamps and snapshots
/// the track, so a clip recorded against a rate-less grid would be clamped
/// again by the next `Document::save`, changing the live timeline outside the
/// undo stack and making undo refuse. `build` takes `&Project` so the caller's
/// batch planner sees the adopted grid too. A refused edit (or batch) restores
/// the previous rate, so a failed paste leaves the sequence unchanged.
fn apply_adopting_fps(
    project: &mut Project,
    history: &mut History,
    track: usize,
    segments: &[Segment],
    from: f64,
    build: impl FnOnce(&Project) -> Result<edit::Batch, EditError>,
) -> Result<Outcome, EditError> {
    let previous = project.fps;
    project.adopt_inserted_fps(track, segments);
    let result = build(project).and_then(|batch| apply(project, history, batch, from));
    if result.is_err() {
        project.fps = previous;
    }
    result
}
