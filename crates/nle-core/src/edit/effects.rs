//! Per-clip effects, and the copy a transition side carries.
//!
//! `add`/`replace`/`remove`/`clear` all run through one `EditOp` batch, so
//! undo restores the clip and any transition side that renders it together.

use crate::project::Project;
use crate::time::Seconds;
use crate::timeline::{Clip, Effect, Segment, TrackKind, Transition, TransitionSource};

use super::util::{track_at, video_track_index};
use super::{Batch, EditError, EditOp};

/// Change a clip's playback speed. nile's timeline is a sequence, so a new
/// duration reflows every follower — **a speed change always ripples**. The
/// source range is untouched; only the timeline span changes.
/// A transition beside a clip whose side carries part of that clip's
/// material. Its `dur` (the crossfade the user chose) and its *outer* source
/// edge (the cut `x` was made at) stay put; only the inner edge — which is
/// also the clip's in/out point — follows the clip's rate.
pub(super) struct AdjacentTransition {
    /// The transition's index in the track.
    pub(super) index: usize,
    /// The transition is *after* the clip: the clip is its outgoing (left)
    /// neighbour and the `a` side carries the clip's tail.
    pub(super) outgoing: bool,
    /// The transition's timeline length.
    pub(super) dur: Seconds,
    /// The fixed source edge: `a.src_out` when outgoing, else `b.src_in`.
    pub(super) outer: Seconds,
    /// The transition as stored, for the replace op.
    pub(super) segment: Segment,
}

/// The transitions in `segs` whose material abuts clip `c` (at `si`), each
/// with the contiguous source edge `add_transition` left: `a.src_in` is the
/// clip's out-point, `b.src_out` its in-point. A span that no longer lines up
/// (the clip was edited some other way) is left alone.
pub(super) fn adjacent_transitions(
    segs: &[Segment],
    si: usize,
    c: &Clip,
) -> Vec<AdjacentTransition> {
    let mut out = Vec::new();
    if let Some(Segment::Transition(t)) = si.checked_sub(1).and_then(|i| segs.get(i))
        && let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            owner: None,
            ..
        } = &t.b
        && *asset == c.asset
        && *src_out == c.asset_in
    {
        out.push(AdjacentTransition {
            index: si - 1,
            outgoing: false,
            dur: t.dur,
            outer: *src_in,
            segment: Segment::Transition(t.clone()),
        });
    }
    if let Some(Segment::Transition(t)) = segs.get(si + 1)
        && let TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            owner: None,
            ..
        } = &t.a
        && *asset == c.asset
        && *src_in == c.asset_out
    {
        out.push(AdjacentTransition {
            index: si + 1,
            outgoing: true,
            dur: t.dur,
            outer: *src_out,
            segment: Segment::Transition(t.clone()),
        });
    }
    out
}

/// Keep the transition sides around `c` carrying its effect list: a transition
/// renders its neighbours' material, effects included, and owns the copy like
/// it owns the trimmed span. Only a side that still lines up with the clip is
/// touched.
fn sync_effect_sides(
    project: &Project,
    track: usize,
    si: usize,
    c: &Clip,
    ops: &mut Vec<EditOp>,
) -> Result<(), EditError> {
    let Some(tr) = project.timeline.track(track) else {
        return Ok(());
    };
    if c.effects.iter().any(Effect::is_keyed) {
        let next = matches!(tr.segments.get(si + 1), Some(Segment::Transition(_)));
        let prev = si > 0 && matches!(tr.segments.get(si - 1), Some(Segment::Transition(_)));
        if next || prev {
            return Err(EditError::KeyedCropTransition(c.id));
        }
    }
    // The transition after this clip uses its tail as `a`.
    if let Some(Segment::Transition(t)) = tr.segments.get(si + 1)
        && let TransitionSource::Clip {
            asset,
            src_in,
            effects,
            owner: None,
            ..
        } = &t.a
        && *asset == c.asset
        && *src_in == c.asset_out
        && *effects != c.effects
    {
        let mut after = t.clone();
        if let TransitionSource::Clip { effects, .. } = &mut after.a {
            *effects = c.effects.clone();
        }
        ops.push(EditOp::Replace {
            track,
            index: si + 1,
            before: Segment::Transition(t.clone()),
            after: Segment::Transition(after),
        });
    }
    // The transition before this clip uses its head as `b`.
    if si > 0
        && let Some(Segment::Transition(t)) = tr.segments.get(si - 1)
        && let TransitionSource::Clip {
            asset,
            src_out,
            effects,
            owner: None,
            ..
        } = &t.b
        && *asset == c.asset
        && *src_out == c.asset_in
        && *effects != c.effects
    {
        let mut after = t.clone();
        if let TransitionSource::Clip { effects, .. } = &mut after.b {
            *effects = c.effects.clone();
        }
        ops.push(EditOp::Replace {
            track,
            index: si - 1,
            before: Segment::Transition(t.clone()),
            after: Segment::Transition(after),
        });
    }
    Ok(())
}

/// Reject an effect the model could not persist. The catalog is another
/// write path into the in-memory project (and previews run it on a clone),
/// so `add_effect_on`/`replace_effect_on` must not rely on save/load
/// validation to catch a negative or unsorted crop key.
fn validate_effect(effect: &Effect) -> Result<(), EditError> {
    effect
        .validation_error()
        .map_or(Ok(()), |why| Err(EditError::InvalidEffect(why)))
}

/// The effects carried by the transition side owned by `clip_id`, if any.
fn owner_effects(t: &Transition, clip_id: u32) -> Option<&Vec<Effect>> {
    [&t.a, &t.b].into_iter().find_map(|side| match side {
        TransitionSource::Clip {
            owner: Some(owner),
            effects,
            ..
        } if *owner == clip_id => Some(effects),
        _ => None,
    })
}

/// Mutable access to the effects carried by the transition side owned by
/// `clip_id`.
fn owner_effects_mut(t: &mut Transition, clip_id: u32) -> Option<&mut Vec<Effect>> {
    let side = if matches!(
        &t.a,
        TransitionSource::Clip { owner: Some(owner), .. } if *owner == clip_id
    ) {
        &mut t.a
    } else if matches!(
        &t.b,
        TransitionSource::Clip { owner: Some(owner), .. } if *owner == clip_id
    ) {
        &mut t.b
    } else {
        return None;
    };
    match side {
        TransitionSource::Clip { effects, .. } => Some(effects),
        TransitionSource::Black => None,
    }
}

/// Drop `Replace` ops whose `before` and `after` are equal. Re-applying the
/// effect a clip already holds builds such an op, and `History::apply` skips
/// an empty batch: a no-op then records no undo step, clears no redo and does
/// not bump `manual_edits`. Compare the built ops, not the request — a side
/// transition may or may not need the same rewrite.
fn drop_unchanged_ops(mut ops: Vec<EditOp>) -> Vec<EditOp> {
    ops.retain(|op| match op {
        EditOp::Replace { before, after, .. } => before != after,
        EditOp::Insert { .. } | EditOp::Remove { .. } => true,
    });
    ops
}

/// Add `effect` to clip `clip_id` on the first video track.
pub fn add_effect(project: &Project, clip_id: u32, effect: Effect) -> Result<Batch, EditError> {
    add_effect_on(project, video_track_index(project)?, clip_id, effect)
}

/// Add `effect` to clip `clip_id`'s effect list (on `track`). One effect per
/// kind: re-adding an existing kind replaces that row in place, so repeated
/// `:effect crop` (or the panel's `c`) adjusts the crop instead of stacking.
pub fn add_effect_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    effect: Effect,
) -> Result<Batch, EditError> {
    validate_effect(&effect)?;
    let tr = track_at(project, track)?;
    // Effects are video filters: on an audio track the model would hold an
    // effect the export graph never applies, so refuse rather than no-op.
    if tr.kind != TrackKind::Video {
        return Err(EditError::EffectsNeedVideo);
    }
    let si = tr
        .clip_addressed_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let before = tr.segments[si].clone();
    let Segment::Clip(c) = &before else {
        return match &before {
            Segment::Transition(t) if owner_effects(t, clip_id).is_some() => {
                if effect.is_keyed() {
                    return Err(EditError::KeyedCropTransition(clip_id));
                }
                let kind = effect.kind();
                let mut after = t.clone();
                let effects = owner_effects_mut(&mut after, clip_id)
                    .expect("owner_effects matched the same side");
                let desc = if let Some(existing) = effects.iter().find(|e| e.kind() == kind) {
                    if existing.is_keyed() && !effect.is_keyed() {
                        return Err(EditError::EffectKeysWouldBeLost(kind));
                    }
                    let i = effects
                        .iter()
                        .position(|e| e.kind() == kind)
                        .expect("existing effect found");
                    effects[i] = effect;
                    format!("edit {kind} on clip #{clip_id}")
                } else {
                    effects.push(effect);
                    format!("effect on clip #{clip_id}")
                };
                let mut ops = vec![EditOp::Replace {
                    track,
                    index: si,
                    before: Segment::Transition(t.clone()),
                    after: Segment::Transition(after),
                }];
                ops = drop_unchanged_ops(ops);
                let desc = if ops.is_empty() {
                    format!("effect on clip #{clip_id} unchanged")
                } else {
                    desc
                };
                Ok(Batch {
                    ops,
                    desc,
                    ..Batch::default()
                })
            }
            Segment::Adjustment(a) => {
                add_adjustment_effect(track, si, clip_id, before.clone(), a, effect)
            }
            Segment::Text(_) => Err(EditError::TextEffects),
            Segment::Sequence(_) => Err(EditError::NestedEffects),
            _ => Err(EditError::ClipNotFound(clip_id)),
        };
    };
    let kind = effect.kind();
    let mut c = c.clone();
    // One effect per kind: a different kind stacks in order (including a
    // keyed effect beside others); replacing a row of the same kind keeps
    // its keys unless the new payload is static, which would drop them.
    if let Some(existing) = c.effects.iter().find(|e| e.kind() == kind)
        && existing.is_keyed()
        && !effect.is_keyed()
    {
        return Err(EditError::EffectKeysWouldBeLost(kind));
    }
    let desc = match c.effects.iter().position(|e| e.kind() == kind) {
        Some(i) => {
            c.effects[i] = effect;
            format!("edit {kind} on clip #{clip_id}")
        }
        None => {
            c.effects.push(effect);
            format!("effect on clip #{clip_id}")
        }
    };
    let mut ops = vec![EditOp::Replace {
        track,
        index: si,
        before,
        after: Segment::Clip(c.clone()),
    }];
    sync_effect_sides(project, track, si, &c, &mut ops)?;
    let ops = drop_unchanged_ops(ops);
    let desc = if ops.is_empty() {
        format!("effect on clip #{clip_id} unchanged")
    } else {
        desc
    };
    Ok(Batch {
        ops,
        desc,
        ..Batch::default()
    })
}

/// Add or replace an effect row on an adjustment layer (one per kind).
fn add_adjustment_effect(
    track: usize,
    si: usize,
    clip_id: u32,
    before: Segment,
    a: &crate::timeline::AdjustmentSegment,
    effect: Effect,
) -> Result<Batch, EditError> {
    let kind = effect.kind();
    if a.effects.iter().any(|e| e.kind() == kind && e.is_keyed()) && !effect.is_keyed() {
        return Err(EditError::EffectKeysWouldBeLost(kind));
    }
    let mut after = a.clone();
    let desc = match after.effects.iter().position(|e| e.kind() == kind) {
        Some(i) => {
            after.effects[i] = effect;
            format!("edit {kind} on adjustment #{clip_id}")
        }
        None => {
            after.effects.push(effect);
            format!("effect on adjustment #{clip_id}")
        }
    };
    let ops = drop_unchanged_ops(vec![EditOp::Replace {
        track,
        index: si,
        before,
        after: Segment::Adjustment(after),
    }]);
    let desc = if ops.is_empty() {
        format!("effect on adjustment #{clip_id} unchanged")
    } else {
        desc
    };
    Ok(Batch {
        ops,
        desc,
        ..Batch::default()
    })
}

/// Replace the effect at `index` on clip `clip_id` (the TUI's edit gesture).
/// One batch, so one undo puts the old effect back.
pub fn replace_effect_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    index: usize,
    effect: Effect,
) -> Result<Batch, EditError> {
    validate_effect(&effect)?;
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::EffectsNeedVideo);
    }
    let si = tr
        .clip_addressed_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let before = tr.segments[si].clone();
    let Segment::Clip(c) = &before else {
        return match &before {
            Segment::Transition(t) if owner_effects(t, clip_id).is_some() => {
                if effect.is_keyed() {
                    return Err(EditError::KeyedCropTransition(clip_id));
                }
                let mut after = t.clone();
                let effects = owner_effects_mut(&mut after, clip_id)
                    .expect("owner_effects matched the same side");
                if index >= effects.len() {
                    return Err(EditError::EffectNotFound(clip_id, index));
                }
                let kind = effect.kind();
                if let Some(dup) = effects.iter().position(|e| e.kind() == kind)
                    && dup != index
                {
                    return Err(EditError::DuplicateEffect(clip_id, kind));
                }
                effects[index] = effect;
                let kind = effects[index].kind();
                let mut ops = vec![EditOp::Replace {
                    track,
                    index: si,
                    before: Segment::Transition(t.clone()),
                    after: Segment::Transition(after),
                }];
                ops = drop_unchanged_ops(ops);
                let desc = if ops.is_empty() {
                    format!("effect on clip #{clip_id} unchanged")
                } else {
                    format!("edit {kind} on clip #{clip_id}")
                };
                Ok(Batch {
                    ops,
                    desc,
                    ..Batch::default()
                })
            }
            Segment::Adjustment(a) => {
                if index >= a.effects.len() {
                    return Err(EditError::EffectNotFound(clip_id, index));
                }
                let kind = effect.kind();
                if let Some(dup) = a.effects.iter().position(|e| e.kind() == kind)
                    && dup != index
                {
                    return Err(EditError::DuplicateEffect(clip_id, kind));
                }
                let mut after = a.clone();
                after.effects[index] = effect;
                let kind = after.effects[index].kind();
                let ops = drop_unchanged_ops(vec![EditOp::Replace {
                    track,
                    index: si,
                    before,
                    after: Segment::Adjustment(after),
                }]);
                let desc = if ops.is_empty() {
                    format!("effect on adjustment #{clip_id} unchanged")
                } else {
                    format!("edit {kind} on adjustment #{clip_id}")
                };
                Ok(Batch {
                    ops,
                    desc,
                    ..Batch::default()
                })
            }
            Segment::Text(_) => Err(EditError::TextEffects),
            Segment::Sequence(_) => Err(EditError::NestedEffects),
            _ => Err(EditError::ClipNotFound(clip_id)),
        };
    };
    if index >= c.effects.len() {
        return Err(EditError::EffectNotFound(clip_id, index));
    }
    // One effect per kind (see `add_effect_on`): rewriting a row into a kind
    // another row already holds would stack the kind and silently drop the
    // row being replaced. The TUI's edit gesture always replaces a row with
    // its own kind; only the CLI's/explicit `--index` can change kinds.
    let kind = effect.kind();
    if let Some(dup) = c.effects.iter().position(|e| e.kind() == kind)
        && dup != index
    {
        return Err(EditError::DuplicateEffect(clip_id, kind));
    }
    let mut after = c.clone();
    after.effects[index] = effect;
    let kind = after.effects[index].kind();
    let mut ops = vec![EditOp::Replace {
        track,
        index: si,
        before,
        after: Segment::Clip(after.clone()),
    }];
    sync_effect_sides(project, track, si, &after, &mut ops)?;
    let ops = drop_unchanged_ops(ops);
    let desc = if ops.is_empty() {
        format!("effect on clip #{clip_id} unchanged")
    } else {
        format!("edit {kind} on clip #{clip_id}")
    };
    Ok(Batch {
        ops,
        desc,
        ..Batch::default()
    })
}

/// `:effect rm` — drop one effect from a clip. `index = None` drops the last
/// one (what a shell user gets without counting rows).
pub fn remove_effect_on(
    project: &Project,
    track: usize,
    clip_id: u32,
    index: Option<usize>,
) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::EffectsNeedVideo);
    }
    let si = tr
        .clip_addressed_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let before = tr.segments[si].clone();
    let Segment::Clip(c) = &before else {
        return match &before {
            Segment::Transition(t) if owner_effects(t, clip_id).is_some() => {
                let mut after = t.clone();
                let effects = owner_effects_mut(&mut after, clip_id)
                    .expect("owner_effects matched the same side");
                let at = match index {
                    Some(i) if i < effects.len() => i,
                    Some(i) => return Err(EditError::EffectNotFound(clip_id, i)),
                    None => effects
                        .len()
                        .checked_sub(1)
                        .ok_or(EditError::NoEffects(clip_id))?,
                };
                let removed = effects.remove(at);
                Ok(Batch {
                    ops: vec![EditOp::Replace {
                        track,
                        index: si,
                        before: Segment::Transition(t.clone()),
                        after: Segment::Transition(after),
                    }],
                    desc: format!("drop {} from clip #{clip_id}", removed.kind()),
                    ..Batch::default()
                })
            }
            Segment::Adjustment(a) => {
                let at = match index {
                    Some(i) if i < a.effects.len() => i,
                    Some(i) => return Err(EditError::EffectNotFound(clip_id, i)),
                    None => a
                        .effects
                        .len()
                        .checked_sub(1)
                        .ok_or(EditError::NoEffects(clip_id))?,
                };
                let mut after = a.clone();
                let removed = after.effects.remove(at);
                Ok(Batch {
                    ops: vec![EditOp::Replace {
                        track,
                        index: si,
                        before,
                        after: Segment::Adjustment(after),
                    }],
                    desc: format!("drop {} from adjustment #{clip_id}", removed.kind()),
                    ..Batch::default()
                })
            }
            Segment::Text(_) => Err(EditError::TextEffects),
            Segment::Sequence(_) => Err(EditError::NestedEffects),
            _ => Err(EditError::ClipNotFound(clip_id)),
        };
    };
    let at = match index {
        Some(i) if i < c.effects.len() => i,
        Some(i) => return Err(EditError::EffectNotFound(clip_id, i)),
        None => c
            .effects
            .len()
            .checked_sub(1)
            .ok_or(EditError::NoEffects(clip_id))?,
    };
    let mut after = c.clone();
    let removed = after.effects.remove(at);
    let mut ops = vec![EditOp::Replace {
        track,
        index: si,
        before,
        after: Segment::Clip(after.clone()),
    }];
    sync_effect_sides(project, track, si, &after, &mut ops)?;
    Ok(Batch {
        ops,
        desc: format!("drop {} from clip #{clip_id}", removed.kind()),
        ..Batch::default()
    })
}

/// `:effect clear` — drop every effect from a clip (one undo step).
pub fn clear_effects_on(project: &Project, track: usize, clip_id: u32) -> Result<Batch, EditError> {
    let tr = track_at(project, track)?;
    if tr.kind != TrackKind::Video {
        return Err(EditError::EffectsNeedVideo);
    }
    let si = tr
        .clip_addressed_index(clip_id)
        .ok_or(EditError::ClipNotFound(clip_id))?;
    let before = tr.segments[si].clone();
    let Segment::Clip(c) = &before else {
        return match &before {
            Segment::Transition(t) if owner_effects(t, clip_id).is_some() => {
                let mut after = t.clone();
                let effects = owner_effects_mut(&mut after, clip_id)
                    .expect("owner_effects matched the same side");
                if effects.is_empty() {
                    return Err(EditError::NoEffects(clip_id));
                }
                let n = effects.len();
                effects.clear();
                Ok(Batch {
                    ops: vec![EditOp::Replace {
                        track,
                        index: si,
                        before: Segment::Transition(t.clone()),
                        after: Segment::Transition(after),
                    }],
                    desc: format!("clear {n} effect(s) from clip #{clip_id}"),
                    ..Batch::default()
                })
            }
            Segment::Adjustment(a) => {
                if a.effects.is_empty() {
                    return Err(EditError::NoEffects(clip_id));
                }
                let n = a.effects.len();
                let mut after = a.clone();
                after.effects.clear();
                Ok(Batch {
                    ops: vec![EditOp::Replace {
                        track,
                        index: si,
                        before,
                        after: Segment::Adjustment(after),
                    }],
                    desc: format!("clear {n} effect(s) from adjustment #{clip_id}"),
                    ..Batch::default()
                })
            }
            Segment::Text(_) => Err(EditError::TextEffects),
            Segment::Sequence(_) => Err(EditError::NestedEffects),
            _ => Err(EditError::ClipNotFound(clip_id)),
        };
    };
    if c.effects.is_empty() {
        return Err(EditError::NoEffects(clip_id));
    }
    let n = c.effects.len();
    let mut after = c.clone();
    after.effects.clear();
    let mut ops = vec![EditOp::Replace {
        track,
        index: si,
        before,
        after: Segment::Clip(after.clone()),
    }];
    sync_effect_sides(project, track, si, &after, &mut ops)?;
    Ok(Batch {
        ops,
        desc: format!("clear {n} effect(s) from clip #{clip_id}"),
        ..Batch::default()
    })
}
