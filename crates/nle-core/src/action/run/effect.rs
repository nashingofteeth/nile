//! Effect actions: add or replace an effect, add a keyframe to any effect
//! kind, and drop effects from a clip.
//!
//! A clip id is unique across tracks, so every one of these resolves the
//! clip's own track first (`--clip N` finds it even when `--track` points
//! elsewhere). Effect keys are validated here, at the catalog boundary, so an
//! invalid key never reaches the project file.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, grid_time};
use crate::timeline::{
    CropKey, CropWindow, Ease, Effect, EqParams, ImageMatteParams, Keyframe, LutParams,
    MatteParams, OffsetParams, ScaleParams, Segment,
};

use super::super::{EffectKeyParams, Outcome, Target};
use super::{apply, resolve_track};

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
    let batch = edit::add_effect_on(project, ti, clip, effect)?;
    apply(project, history, batch, from)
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
        (Effect::ImageMatte { keys, .. }, EffectKeyParams::ImageMatte { path }) => {
            if path.trim().is_empty() {
                return Err(EditError::InvalidEffect(
                    "image matte path must not be empty",
                ));
            }
            upsert(
                keys,
                Keyframe::new(at, ease, ImageMatteParams { path: path.clone() }),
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
    let batch = edit::clear_effects_on(project, ti, clip)?;
    apply(project, history, batch, from)
}
