//! The action executor: one pure `match` from [`Action`] to a model edit.
//!
//! Kept apart from the catalog in [`super`] so the dispatch and the sync
//! planner (a child module) can grow without the DTO growing with them.

use crate::annotation::Anchor;
use crate::edit::{self, EditError, History};
use crate::extend;
use crate::project::Project;
use crate::time::{Seconds, frame_of, grid_time, secs_f64};
use crate::timeline::{CropKey, Effect, Segment};

mod ops;
mod sync;
mod tracks;

use super::parse::transition_frames;
use ops::{arm, delete_batch, resolve_track, segment_at, yank_desc};
pub use tracks::track_label;
use tracks::{purge_stumps, track_rm};
use sync::{apply_synced, is_base_video_track, next_id_after};
#[cfg(test)]
pub(crate) use sync::track_shift;
use super::{
    Action, GapLen, Outcome, Register, Target, TransitionLen, annotation_point_at,
    land_on_blend,
};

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
        Action::TrimIn { track, at, ripple } => {
            let batch = edit::trim_at_on(project, *track, *at, false, *ripple)?;
            apply_synced(project, history, *track, batch, from, Some(*at))
        }
        Action::TrimOut { track, at, ripple } => {
            let batch = edit::trim_at_on(project, *track, *at, true, *ripple)?;
            apply_synced(project, history, *track, batch, from, Some(*at))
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
        } => {
            let fps = project.fps.ok_or(EditError::NoFps)?;
            let existing = edit::transition_at(project, *track, *at)?;
            let Some((_, transition, _)) = existing else {
                // No blend at the position: frames/dur add one; a rate can
                // only retime an existing blend. The saturating cast (a
                // `--dur 1e300` → `i64::MAX` frame count) is refused by
                // `transition_frames` before any rational math runs.
                let requested = match len {
                    TransitionLen::Frames(n) => *n,
                    TransitionLen::Seconds(s) => {
                        if s.is_finite() {
                            (*s * secs_f64(&fps)).round() as i64
                        } else {
                            0
                        }
                    }
                    TransitionLen::Percent(_) => {
                        return Err(EditError::NoTransition(format!("{at} s")));
                    }
                };
                let dur = transition_frames(requested, &fps)?;
                // `add_transition` ids the blend with the next segment id;
                // keep it so the playhead can land in the new blend below.
                let blend_id = project.next_clip_id()?;
                let batch = edit::add_transition(project, *track, *at, *kind, dur)?;
                let mut out = apply_synced(project, history, *track, batch, from, None)?;
                land_on_blend(project, *track, blend_id, &mut out);
                return Ok(out);
            };
            // An existing blend is retimed; its kind stays.
            let requested = match len {
                TransitionLen::Frames(n) => *n,
                TransitionLen::Seconds(s) => {
                    if s.is_finite() {
                        (*s * secs_f64(&fps)).round() as i64
                    } else {
                        0
                    }
                }
                TransitionLen::Percent(p) => {
                    if !p.is_finite() || *p <= 0.0 {
                        return Err(EditError::BadSpeed(format!("{p}")));
                    }
                    let old_frames = (transition.dur * fps).round().to_integer();
                    ((old_frames as f64 * 100.0 / p).round() as i64).max(1)
                }
            };
            let dur = transition_frames(requested, &fps)?;
            let blend_id = transition.id;
            let Some(batch) = edit::retime_transition_on(project, *track, *at, dur)? else {
                return Ok(Outcome {
                    desc: "transition unchanged".to_string(),
                    changed: false,
                    playhead: None,
                });
            };
            let mut out = apply_synced(project, history, *track, batch, from, None)?;
            land_on_blend(project, *track, blend_id, &mut out);
            Ok(out)
        }
        Action::AddEffect {
            track,
            clip,
            effect,
            index,
        } => {
            // A clip id is unique across tracks, so `--clip N` finds its own
            // track (as delete/yank/speed already do) — the `--track` default
            // must not hide a clip that lives elsewhere.
            let ti = resolve_track(project, *track, Target::Clip(*clip))?;
            let batch = match index {
                Some(i) => edit::replace_effect_on(project, ti, *clip, *i, effect.clone())?,
                None => edit::add_effect_on(project, ti, *clip, effect.clone())?,
            };
            apply(project, history, batch, from)
        }
        Action::CropKey {
            track,
            clip,
            at,
            x,
            y,
            w,
            h,
        } => {
            let ti = resolve_track(project, *track, Target::Clip(*clip))?;
            let tr = project
                .timeline
                .track(ti)
                .ok_or(EditError::TrackNotFound(ti))?;
            let si = tr.clip_index(*clip).ok_or(EditError::ClipNotFound(*clip))?;
            let Segment::Clip(c) = &tr.segments[si] else {
                return Err(EditError::ClipNotFound(*clip));
            };
            let start = tr.start_of(si);
            let at = grid_time(project.fps.as_ref(), *at);
            if at < start || at >= start + c.duration() {
                return Err(EditError::CropKeyOutside);
            }
            let Some(pos) = c
                .effects
                .iter()
                .position(|e| matches!(e, Effect::Crop { .. }))
            else {
                return Err(EditError::NoCropEffect);
            };
            let mut effect = c.effects[pos].clone();
            let Effect::Crop { keys, .. } = &mut effect else {
                unreachable!("position found a crop");
            };
            let key = CropKey {
                at: at - start,
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            };
            let key = CropKey {
                h: key.snapped_h().ok_or(EditError::CropKeyHeight)?,
                ..key
            };
            match keys.binary_search_by(|probe| probe.at.cmp(&key.at)) {
                Ok(i) => keys[i] = key,
                Err(i) => keys.insert(i, key),
            }
            let batch = edit::add_effect_on(project, ti, *clip, effect)?;
            apply(project, history, batch, from)
        }
        Action::RemoveEffect { track, clip, index } => {
            let ti = resolve_track(project, *track, Target::Clip(*clip))?;
            let batch = edit::remove_effect_on(project, ti, *clip, *index)?;
            apply(project, history, batch, from)
        }
        Action::ClearEffects { track, clip } => {
            let ti = resolve_track(project, *track, Target::Clip(*clip))?;
            let batch = edit::clear_effects_on(project, ti, *clip)?;
            apply(project, history, batch, from)
        }
        Action::Delete {
            track,
            target,
            ripple,
        } => {
            let ti = resolve_track(project, *track, *target)?;
            let batch = delete_batch(project, ti, *target, *ripple)?;
            apply_synced(project, history, ti, batch, from, None)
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
            let batch = if *ripple {
                let mut batch = edit::paste_ripple_on(project, *track, &seg, *at)?;
                // The base video track is the master sequence: inserting
                // there shifts the other tracks by the inserted span, so a
                // separate audio/overlay track does not fall out of sync.
                // Inserts on an overlay/audio track stay local (layering a
                // clip at 0 must not push the base right).
                if is_base_video_track(project, *track) && !matches!(seg, Segment::Transition(_)) {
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
                batch
            } else {
                edit::paste_on(project, *track, &seg, *at)?
            };
            apply(project, history, batch, from)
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
            if start > end || *end >= tr.segments.len() {
                return Err(EditError::SegmentNotFound((*start).min(*end)));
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
            let mut out = apply(project, history, batch, from)?;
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
            let playhead = frame_of(project.fps.as_ref(), from);
            let sequence = project.active_id();
            let id = history.add_annotation(
                project,
                sequence,
                kind.clone(),
                anchor.clone(),
                playhead,
            )?;
            Ok(Outcome {
                desc: format!("added annotation #{id}"),
                changed: true,
                playhead: None,
            })
        }
        Action::AnnotationAddAt {
            track,
            at,
            to,
            kind,
        } => {
            let playhead = frame_of(project.fps.as_ref(), from);
            let sequence = project.active_id();
            let at = grid_time(project.fps.as_ref(), *at);
            let (start, end) = match to {
                None => {
                    let point = annotation_point_at(project, *track, at, false)?;
                    (point, point)
                }
                Some(to) => {
                    let to = grid_time(project.fps.as_ref(), *to);
                    if to < at {
                        return Err(EditError::AnnotationRange);
                    }
                    if to == at {
                        let point = annotation_point_at(project, *track, at, false)?;
                        (point, point)
                    } else {
                        (
                            annotation_point_at(project, *track, at, false)?,
                            annotation_point_at(project, *track, to, true)?,
                        )
                    }
                }
            };
            let id = history.add_annotation(
                project,
                sequence,
                kind.clone(),
                Anchor::Timeline { start, end },
                playhead,
            )?;
            Ok(Outcome {
                desc: format!("added annotation #{id}"),
                changed: true,
                playhead: None,
            })
        }
        Action::AnnotationRemove { id } => {
            let playhead = frame_of(project.fps.as_ref(), from);
            let sequence = project.active_id();
            let desc = history.remove_annotation(project, sequence, *id, playhead)?;
            Ok(Outcome {
                desc,
                changed: true,
                playhead: None,
            })
        }
        Action::AnnotationResolve { id } => {
            let playhead = frame_of(project.fps.as_ref(), from);
            let sequence = project.active_id();
            let (desc, changed) = history.resolve_annotation(project, sequence, *id, playhead)?;
            Ok(Outcome {
                desc,
                changed,
                playhead: None,
            })
        }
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

/// Apply a batch as one undo step (the playhead `from` is recorded so
/// undo returns there).
pub(super) fn apply(
    project: &mut Project,
    history: &mut History,
    batch: edit::Batch,
    from: f64,
) -> Result<Outcome, EditError> {
    let desc = batch.desc.clone();
    let at_frame = frame_of(project.fps.as_ref(), from);
    history.apply(project, batch, at_frame)?;
    Ok(Outcome {
        desc,
        changed: true,
        playhead: None,
    })
}
