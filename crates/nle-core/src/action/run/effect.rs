//! Effect actions: add or replace an effect, add a crop keyframe, and drop
//! effects from a clip.
//!
//! A clip id is unique across tracks, so every one of these resolves the
//! clip's own track first (`--clip N` finds it even when `--track` points
//! elsewhere). Crop keys are validated here, at the catalog boundary, so an
//! invalid key never reaches the project file.

use crate::edit::{self, EditError, History};
use crate::project::Project;
use crate::time::{Seconds, grid_time};
use crate::timeline::{CropKey, Ease, Effect, Segment};

use super::super::{Outcome, Target};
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

/// Add or replace a crop keyframe on a clip at timeline position `at`.
#[allow(clippy::too_many_arguments)]
pub(super) fn crop_key(
    project: &mut Project,
    history: &mut History,
    track: usize,
    clip: u32,
    at: f64,
    x: f64,
    y: f64,
    w: f64,
    h: f64,
    ease: Ease,
    from: f64,
) -> Result<Outcome, EditError> {
    let ti = resolve_track(project, track, Target::Clip(clip))?;
    let tr = project
        .timeline
        .track(ti)
        .ok_or(EditError::TrackNotFound(ti))?;
    let si = tr
        .clip_or_text_index(clip)
        .ok_or(EditError::ClipNotFound(clip))?;
    let Segment::Clip(c) = &tr.segments[si] else {
        return match &tr.segments[si] {
            Segment::Text(_) => Err(EditError::TextEffects),
            _ => Err(EditError::ClipNotFound(clip)),
        };
    };
    let start = tr.start_of(si);
    let at = grid_time(project.fps.as_ref(), at);
    if at < start || at >= start + c.duration() {
        return Err(EditError::CropKeyOutside);
    }
    // A keyed crop can't sit beside a blend, and that obstruction exists
    // before the crop does: name it instead of sending the user to add a crop
    // that would then be refused.
    let beside = (si > 0 && matches!(tr.segments[si - 1], Segment::Transition(_)))
        || (si + 1 < tr.segments.len() && matches!(tr.segments[si + 1], Segment::Transition(_)));
    if beside {
        return Err(EditError::KeyedCropTransition(clip));
    }
    let Some(pos) = c
        .effects
        .iter()
        .position(|e| matches!(e, Effect::Crop { .. }))
    else {
        return Err(EditError::NoCropEffect);
    };
    let mut effect = c.effects[pos].clone();
    let origin = match &effect {
        Effect::Crop { origin, .. } => *origin,
        _ => unreachable!("position found a crop"),
    };
    // The playhead is local to the visible clip; keys live on the authored
    // line, which a split/trim-in shifts by `origin`. A head extension holds
    // the base before authored 0; authoring a key there anchors the line at
    // the visible head first so the whole visible clip stays authorable.
    let mut authored = at - start + origin;
    if authored < Seconds::from_integer(0) {
        if !effect.rebase_crop_to_head() {
            return Err(EditError::InvalidEffect("crop key time is out of range"));
        }
        authored = at - start;
    }
    let Effect::Crop { keys, .. } = &mut effect else {
        unreachable!("position found a crop");
    };
    let key = CropKey {
        at: authored,
        x,
        y,
        w,
        h,
        ease,
    };
    let key = CropKey {
        h: key.snapped_h().ok_or(EditError::CropKeyHeight)?,
        ..key
    };
    match keys.binary_search_by(|probe| probe.at.cmp(&key.at)) {
        Ok(i) => keys[i] = key,
        Err(i) => keys.insert(i, key),
    }
    let batch = edit::add_effect_on(project, ti, clip, effect)?;
    apply(project, history, batch, from)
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
