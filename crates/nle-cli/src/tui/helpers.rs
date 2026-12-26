//! Panel-state accessors shared by the event loop and the key modes: the
//! pool/fx/jobs `Mode` readers and the clip lookups they need. `Mode` and
//! `PoolState` are `Copy`, so those hand back owned values and each borrow
//! ends at the statement; `FxState` is borrowed. That is what lets a handler
//! hold `&mut App` while also touching `project`/`history`.

use nle_core::timeline::{Effect, Segment as TimelineSegment};
use nle_core::{Clip, Project, Seconds};

use super::actions::grid_time;
use super::motion::secs;
use super::{App, FxForm, FxState, Mode};

/// One effect-capable segment's view for the effects panel and keyframe
/// editors: a media clip or a transparent adjustment layer, both addressed by
/// their shared sequence-wide id.
#[derive(Debug, Clone, Copy)]
pub(crate) struct FxTarget<'a> {
    pub(crate) id: u32,
    pub(crate) kind: &'static str,
    pub(crate) duration: Seconds,
    pub(crate) effects: &'a [Effect],
}

/// Snapshot the pool's selected asset and preview clock for the next open.
pub(crate) fn remember_pool(app: &mut App) {
    let (sel, pos) = match &app.mode {
        Mode::Pool(p) => (p.sel, p.pos),
        _ => return,
    };
    app.last_pool_sel = sel;
    app.last_pool_pos = pos;
    app.last_pool_asset = app.project.media.get(sel).map(|a| a.id);
}

/// Pool-state accessors. `Mode::Pool` is `Copy`, so these take/return owned
/// values and each borrow ends at the statement. That is what lets pool
/// handlers stay `&mut App` while also touching `project`/`history` — a helper
/// returning `&mut PoolState` would borrow all of `App` and collide.
pub(crate) fn is_effect_keys(app: &App) -> bool {
    matches!(app.mode, Mode::EffectKeys(_))
}

/// The clip/adjustment's `(track, segment, timeline_start)` on the active
/// sequence.
pub(crate) fn clip_location(
    project: &Project,
    id: u32,
) -> Option<(usize, usize, nle_core::Seconds)> {
    for (ti, track) in project.timeline.tracks.iter().enumerate() {
        for (si, seg) in track.segments.iter().enumerate() {
            let matches_id = match seg {
                TimelineSegment::Clip(c) => c.id == id,
                TimelineSegment::Adjustment(a) => a.id == id,
                _ => false,
            };
            if matches_id {
                return Some((ti, si, track.start_of(si)));
            }
        }
    }
    None
}

pub(crate) fn is_pool(app: &App) -> bool {
    matches!(app.mode, Mode::Pool(_))
}

pub(crate) fn pool_sel(app: &App) -> Option<usize> {
    match &app.mode {
        Mode::Pool(p) => Some(p.sel),
        _ => None,
    }
}

pub(crate) fn set_pool_sel(app: &mut App, sel: usize) {
    if let Mode::Pool(p) = &mut app.mode {
        p.sel = sel;
    }
}

pub(crate) fn pool_pos(app: &App) -> f64 {
    match &app.mode {
        Mode::Pool(p) => p.pos,
        _ => 0.0,
    }
}

pub(crate) fn set_pool_pos(app: &mut App, pos: f64) {
    if let Mode::Pool(p) = &mut app.mode {
        p.pos = pos;
    }
}

pub(crate) fn pool_resume(app: &App) -> f64 {
    match &app.mode {
        Mode::Pool(p) => p.resume,
        _ => 0.0,
    }
}

pub(crate) fn is_fx(app: &App) -> bool {
    matches!(app.mode, Mode::Fx(_))
}

/// Whether the server-owned job queue panel owns the info area.
pub(crate) fn is_jobs(app: &App) -> bool {
    matches!(app.mode, Mode::Jobs(_))
}

/// Whether the read-only history panel owns the info area.
pub(crate) fn is_history(app: &App) -> bool {
    matches!(app.mode, Mode::History(_))
}

/// Whether the intent-review panel owns the info area.
pub(crate) fn is_intents(app: &App) -> bool {
    matches!(app.mode, Mode::Intents(_))
}

/// Whether the sequence-switcher panel owns the info area.
pub(crate) fn is_sequences(app: &App) -> bool {
    matches!(app.mode, Mode::Sequences(_))
}

/// Whether the marker panel owns the info area.
pub(crate) fn is_settings(app: &App) -> bool {
    matches!(app.mode, Mode::Settings(_))
}

pub(crate) fn is_markers(app: &App) -> bool {
    matches!(app.mode, Mode::Markers(_))
}

/// Whether the transcript text-edit panel owns the info area.
pub(crate) fn is_transcript(app: &App) -> bool {
    matches!(app.mode, Mode::Transcript(_))
}

/// A copy of the panel state: the handlers mutate `app` (and call
/// `run_action`), so a `&mut FxState` borrow would collide with the rest.
pub(crate) fn fx_state(app: &App) -> Option<&FxState> {
    match &app.mode {
        Mode::Fx(st) => Some(st),
        _ => None,
    }
}

pub(crate) fn fx_state_mut(app: &mut App) -> Option<&mut FxState> {
    match &mut app.mode {
        Mode::Fx(st) => Some(st),
        _ => None,
    }
}

pub(crate) fn set_fx_sel(app: &mut App, sel: usize) {
    if let Some(st) = fx_state_mut(app) {
        st.sel = sel;
    }
}

pub(crate) fn set_fx_form(app: &mut App, form: Option<FxForm>) {
    if let Some(st) = fx_state_mut(app) {
        st.form = form;
    }
}

/// Keep the cursor on a row after an edit shrank the list.
pub(crate) fn clamp_fx_sel(app: &mut App) {
    let Some(st) = fx_state(app) else { return };
    let n = fx_target(app).map_or(0, |t| t.effects.len());
    let sel = st.sel.min(n.saturating_sub(1));
    set_fx_sel(app, sel);
}

/// The clip with `id` on any track — clip ids are unique across the timeline.
#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn clip_by_id(project: &Project, id: u32) -> Option<&Clip> {
    project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .find_map(|seg| match seg {
            TimelineSegment::Clip(c) if c.id == id => Some(c),
            _ => None,
        })
}

/// Resolve an effect-capable segment (media clip or adjustment layer) by its
/// shared id on any track.
pub(crate) fn fx_target_by_id(project: &Project, id: u32) -> Option<FxTarget<'_>> {
    project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .find_map(|seg| match seg {
            TimelineSegment::Clip(c) if c.id == id => Some(FxTarget {
                id: c.id,
                kind: "clip",
                duration: c.duration(),
                effects: &c.effects,
            }),
            TimelineSegment::Adjustment(a) if a.id == id => Some(FxTarget {
                id: a.id,
                kind: "adjustment",
                duration: a.duration,
                effects: &a.effects,
            }),
            _ => None,
        })
}

pub(crate) fn fx_target(app: &App) -> Option<FxTarget<'_>> {
    let st = fx_state(app)?;
    fx_target_by_id(&app.project, st.clip)
}

#[cfg_attr(not(test), allow(dead_code))]
pub(crate) fn fx_clip(app: &App) -> Option<FxTarget<'_>> {
    fx_target(app)
}

/// The adjustment layer under `t` (or ending exactly there at a cut), the
/// `x` panel's fallback target when no media clip is under the playhead.
pub(crate) fn adjustment_under(
    project: &Project,
    t: f64,
    ti: usize,
) -> Option<&nle_core::timeline::AdjustmentSegment> {
    let track = project.timeline.track(ti)?;
    if let Some(si) = track.index_at(grid_time(project, t))
        && let TimelineSegment::Adjustment(a) = &track.segments[si]
    {
        return Some(a);
    }
    let mut acc = 0.0;
    for seg in &track.segments {
        acc += secs(&seg.duration());
        if (acc - t).abs() < 1e-6
            && let TimelineSegment::Adjustment(a) = seg
        {
            return Some(a);
        }
    }
    None
}

/// The clip ending exactly at `t` — the left neighbour at a cut whose right
/// side is a gap (where `clip_under` finds no clip).
pub(crate) fn clip_ending_at(project: &Project, t: f64, ti: usize) -> Option<&Clip> {
    let track = project.timeline.track(ti)?;
    let mut acc = 0.0;
    for seg in &track.segments {
        acc += secs(&seg.duration());
        if (acc - t).abs() < 1e-6 {
            return match seg {
                TimelineSegment::Clip(c) => Some(c),
                _ => None,
            };
        }
    }
    None
}
