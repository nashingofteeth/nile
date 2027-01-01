//! Effect actions: add or replace an effect, add a keyframe to any effect
//! kind, and drop effects from a clip.
//!
//! A clip id is unique across tracks, so every one of these resolves the
//! clip's own track first (`--clip N` finds it even when `--track` points
//! elsewhere). Effect keys are validated here, at the catalog boundary, so an
//! invalid key never reaches the project file.

use std::collections::HashSet;

use crate::edit::{self, Batch, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, grid_time};
use crate::timeline::{
    CropKey, CropWindow, Ease, Effect, EqParams, ImageMatteParams, Keyframe, LutParams,
    MatteParams, OffsetParams, ScaleParams, Segment, TrackKind,
};

use super::super::{EffectKeyParams, Outcome, Target};
use super::{apply, resolve_track};

/// Video members of the clip's link group, when more than one video member
/// exists. A video+audio pair has one video member, so its effect stays local
/// (audio cannot carry effects); multi-cam video groups edit together.
fn linked_video_members(
    project: &Project,
    track: usize,
    clip: u32,
) -> Result<Option<Vec<(usize, u32)>>, EditError> {
    let Some(tr) = project.timeline.track(track) else {
        return Ok(None);
    };
    if tr.kind != TrackKind::Video {
        return Ok(None);
    }
    let Some(index) = tr.clip_index(clip) else {
        return Ok(None);
    };
    let Segment::Clip(c) = &tr.segments[index] else {
        return Ok(None);
    };
    let Some(link) = c.link else {
        return Ok(None);
    };
    let members = super::linked::members_of(project, link)?;
    let video: Vec<(usize, u32)> = members
        .into_iter()
        .filter(|m| {
            project
                .timeline
                .track(m.track)
                .is_some_and(|tr| tr.kind == TrackKind::Video)
        })
        .map(|m| (m.track, m.clip.id))
        .collect();
    Ok((video.len() >= 2).then_some(video))
}

/// Plan the same effect edit on every video member, on a clone, then apply
/// once as a single undo entry.
fn fanout_effect(
    project: &mut Project,
    history: &mut History,
    members: &[(usize, u32)],
    from: f64,
    mut plan: impl FnMut(&Project, usize, u32) -> Result<Batch, EditError>,
) -> Result<Outcome, EditError> {
    let mut working = project.clone();
    let mut ops = Vec::new();
    let mut touched = HashSet::new();
    let mut desc = String::new();
    for &(track, clip) in members {
        let batch = plan(&working, track, clip)?;
        if desc.is_empty() {
            desc = batch.desc.clone();
        }
        for op in &batch.ops {
            op.apply(&mut working)?;
        }
        ops.extend(batch.ops);
        touched.insert(track);
    }
    desc = format!("{} (linked {} clips)", desc, members.len());
    if ops.is_empty() {
        return Ok(Outcome {
            desc,
            changed: false,
            playhead: None,
        });
    }
    let linked_plan = super::linked::LinkedPlan {
        ops,
        skip_sync: touched.clone(),
        touched,
        desc,
    };
    super::linked::apply_plan(project, history, linked_plan, from)
}

/// Append an effect to a clip, or replace the one at `index`.
pub(super) fn add(
    project: &mut Project,
    history: &mut History,
    track: usize,
    clip: u32,
    effect: &Effect,
    index: Option<usize>,
    from: f64,
) -> Result<Outcome, EditError> {
    // A clip id is unique across tracks, so `--clip N` finds its own
    // track (as delete/yank/speed already do) — the `--track` default
    // must not hide a clip that lives elsewhere.
    let ti = resolve_track(project, track, Target::Clip(clip))?;
    if let Some(members) = linked_video_members(project, ti, clip)? {
        let effect = effect.clone();
        return fanout_effect(
            project,
            history,
            &members,
            from,
            move |p, t, c| match index {
                Some(i) => edit::replace_effect_on(p, t, c, i, effect.clone()),
                None => edit::add_effect_on(p, t, c, effect.clone()),
            },
        );
    }
    let batch = match index {
        Some(i) => edit::replace_effect_on(project, ti, clip, i, effect.clone())?,
        None => edit::add_effect_on(project, ti, clip, effect.clone())?,
    };
    apply(project, history, batch, from)
}

/// Add or replace a keyframe on the clip's effect of `params.kind()` at
/// timeline position `at`.
#[allow(clippy::too_many_arguments)]
pub(super) fn effect_key(
    project: &mut Project,
    history: &mut History,
    track: usize,
    clip: u32,
    at: f64,
    params: &EffectKeyParams,
    ease: Ease,
    from: f64,
) -> Result<Outcome, EditError> {
    let ti = resolve_track(project, track, Target::Clip(clip))?;
    if let Some(members) = linked_video_members(project, ti, clip)? {
        return fanout_effect(project, history, &members, from, |p, t, c| {
            plan_key(p, t, c, at, params, ease)
        });
    }
    let batch = plan_key(project, ti, clip, at, params, ease)?;
    apply(project, history, batch, from)
}

fn plan_key(
    project: &Project,
    ti: usize,
    clip: u32,
    at: f64,
    params: &EffectKeyParams,
    ease: Ease,
) -> Result<Batch, EditError> {
    let tr = project
        .timeline
        .track(ti)
        .ok_or(EditError::TrackNotFound(ti))?;
    let si = tr
        .clip_addressed_index(clip)
        .ok_or(EditError::ClipNotFound(clip))?;
    let (duration, effects) = match &tr.segments[si] {
        Segment::Clip(c) => (c.duration(), &c.effects),
        Segment::Adjustment(a) => (a.duration, &a.effects),
        Segment::Text(_) => return Err(EditError::TextEffects),
        Segment::Sequence(_) => return Err(EditError::NestedEffects),
        Segment::Transition(t) if t.a.owner() == Some(clip) || t.b.owner() == Some(clip) => {
            return Err(EditError::KeyedCropTransition(clip));
        }
        _ => return Err(EditError::ClipNotFound(clip)),
    };
    let start = tr.start_of(si);
    let at = grid_time(project.fps.as_ref(), at);
    if at < start || at >= start + duration {
        return Err(EditError::EffectKeyOutside(params.kind()));
    }
    // A keyed effect can't sit beside a blend, and that obstruction exists
    // before the effect does: name it instead of sending the user to add an
    // effect that would then be refused.
    let beside = (si > 0 && matches!(tr.segments[si - 1], Segment::Transition(_)))
        || (si + 1 < tr.segments.len() && matches!(tr.segments[si + 1], Segment::Transition(_)));
    if beside && matches!(tr.segments[si], Segment::Clip(_)) {
        return Err(EditError::KeyedCropTransition(clip));
    }
    let kind = params.kind();
    let Some(pos) = effects.iter().position(|e| e.kind() == kind) else {
        return Err(if kind == "crop" {
            EditError::NoCropEffect
        } else {
            EditError::InvalidEffect("add the effect before adding a key")
        });
    };
    let mut effect = effects[pos].clone();
    let origin = effect.origin();
    // The playhead is local to the visible clip; keys live on the authored
    // line, which a split/trim-in shifts by `origin`. A head extension holds
    // the base before authored 0; authoring a key there anchors the line at
    // the visible head first so the whole visible clip stays authorable.
    let mut authored = at - start + origin;
    if authored < Seconds::from_integer(0) {
        if !effect.rebase_crop_to_head() {
            return Err(EditError::InvalidEffect("effect key time is out of range"));
        }
        authored = at - start;
    }
    insert_key(&mut effect, authored, params, ease)?;
    edit::add_effect_on(project, ti, clip, effect)
}

/// Insert or replace a key by authored time in an ascending key list.
fn upsert<P>(keys: &mut Vec<Keyframe<P>>, key: Keyframe<P>) {
    match keys.binary_search_by(|probe| probe.at.cmp(&key.at)) {
        Ok(i) => keys[i] = key,
        Err(i) => keys.insert(i, key),
    }
}

/// Place one typed parameter snapshot on the matching effect row. Crop
/// heights still snap to the authoring rung; a LUT path must be non-empty;
/// the range checks run through the model's validation on the add/replace.
fn insert_key(
    effect: &mut Effect,
    at: Seconds,
    params: &EffectKeyParams,
    ease: Ease,
) -> Result<(), EditError> {
    match (effect, params) {
        (Effect::Crop { keys, .. }, EffectKeyParams::Crop { x, y, w, h }) => {
            let window = CropWindow {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            };
            let h = window.snapped_h().ok_or(EditError::CropKeyHeight)?;
            upsert(keys, CropKey::of(at, *x, *y, *w, h, ease));
        }
        (Effect::Scale { keys, .. }, EffectKeyParams::Scale { w, h }) => {
            upsert(keys, Keyframe::new(at, ease, ScaleParams { w: *w, h: *h }));
        }
        (Effect::Offset { keys, .. }, EffectKeyParams::Offset { x, y }) => {
            upsert(keys, Keyframe::new(at, ease, OffsetParams { x: *x, y: *y }));
        }
        (
            Effect::Matte { keys, .. },
            EffectKeyParams::Matte {
                x,
                y,
                w,
                h,
                feather,
            },
        ) => {
            upsert(
                keys,
                Keyframe::new(
                    at,
                    ease,
                    MatteParams {
                        x: *x,
                        y: *y,
                        w: *w,
                        h: *h,
                        feather: *feather,
                    },
                ),
            );
        }
        (
            Effect::Eq { keys, .. },
            EffectKeyParams::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
            },
        ) => {
            upsert(
                keys,
                Keyframe::new(
                    at,
                    ease,
                    EqParams {
                        brightness: *brightness,
                        contrast: *contrast,
                        saturation: *saturation,
                        temperature: *temperature,
                        tint: *tint,
                        highlights: *highlights,
                        shadows: *shadows,
                    },
                ),
            );
        }
        (
            Effect::ImageMatte { keys, .. },
            EffectKeyParams::ImageMatte {
                path,
                channel,
                invert,
            },
        ) => {
            if path.trim().is_empty() {
                return Err(EditError::InvalidEffect(
                    "image matte path must not be empty",
                ));
            }
            upsert(
                keys,
                Keyframe::new(
                    at,
                    ease,
                    ImageMatteParams {
                        path: path.clone(),
                        channel: *channel,
                        invert: *invert,
                    },
                ),
            );
        }
        (Effect::Lut { keys, .. }, EffectKeyParams::Lut { path }) => {
            if path.trim().is_empty() {
                return Err(EditError::InvalidEffect("lut path must not be empty"));
            }
            upsert(
                keys,
                Keyframe::new(at, ease, LutParams { path: path.clone() }),
            );
        }
        _ => {
            return Err(EditError::InvalidEffect(
                "effect key does not match the clip's effect kind",
            ));
        }
    }
    Ok(())
}

/// Drop one effect from a clip (`index: None` = the last one).
pub(super) fn remove(
    project: &mut Project,
    history: &mut History,
    track: usize,
    clip: u32,
    index: Option<usize>,
    from: f64,
) -> Result<Outcome, EditError> {
    let ti = resolve_track(project, track, Target::Clip(clip))?;
    if let Some(members) = linked_video_members(project, ti, clip)? {
        return fanout_effect(project, history, &members, from, |p, t, c| {
            edit::remove_effect_on(p, t, c, index)
        });
    }
    let batch = edit::remove_effect_on(project, ti, clip, index)?;
    apply(project, history, batch, from)
}

/// Drop every effect from a clip.
pub(super) fn clear(
    project: &mut Project,
    history: &mut History,
    track: usize,
    clip: u32,
    from: f64,
) -> Result<Outcome, EditError> {
    let ti = resolve_track(project, track, Target::Clip(clip))?;
    if let Some(members) = linked_video_members(project, ti, clip)? {
        return fanout_effect(project, history, &members, from, |p, t, c| {
            edit::clear_effects_on(p, t, c)
        });
    }
    let batch = edit::clear_effects_on(project, ti, clip)?;
    apply(project, history, batch, from)
}
