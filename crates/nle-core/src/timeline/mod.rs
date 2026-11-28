//! The timeline: tracks of sequential segments — clips and gaps.
//!
//! A track is a *sequence*: segments play back-to-back, and a clip's
//! start is DERIVED (the sum of the durations before it). Overlaps are
//! unrepresentable; gaps — leading, interior, trailing — are ordinary
//! segments, not special state. Removing a segment IS a ripple; replacing
//! a clip with a gap IS "leave a gap".

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::time::{
    Seconds, checked_add, checked_div, checked_frames_to_seconds, checked_mul, checked_sub,
    format_seconds, rational_ser, secs_f64,
};

/// Why a timeline operation or validation failed.
#[derive(Debug, Error)]
#[rustfmt::skip] pub enum TimelineError {
    /// The timeline has no video track.
    #[error("no video track in timeline")]
    NoVideoTrack,
    /// No clip with that id on any track.
    #[error("clip #{0} not found")]
    ClipNotFound(u32),
    /// No segment at that 0-based index in the track.
    #[error("no segment at index {0}")]
    SegmentNotFound(usize),
    /// The timeline's invariants are broken; the string says how.
    #[error("timeline corrupt: {0}")]
    Corrupt(String),
    /// A track exceeds [`MAX_TIMELINE_SECONDS`].
    #[error("a track is {len} s long — the timeline limit is {limit} s")]
    TooLong { /** The offending length. */ len: String, /** The limit, in seconds. */ limit: i64 },
}

mod effects;

pub use effects::{CROP_RUNGS, CropKey, Effect, EffectGeometry};

/// The longest timeline we accept, in seconds — a day. Not a workflow
/// limit (nobody edits a day): it is the guard that keeps duration sums
/// (i64 rationals) from overflowing, which wraps a track's length
/// negative in release builds and panics in debug ones.
pub const MAX_TIMELINE_SECONDS: i64 = 24 * 60 * 60;

/// What a track carries: picture or sound.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    /// Picture track; layers bottom→top at export.
    Video,
    /// Sound track; mixes into the programme audio.
    Audio,
}


/// One piece of media on a track. Its timeline position is derived from
/// the segments before it — a clip only owns its source range.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Id of the pooled asset this clip reads.
    pub asset: u32,
    /// Source in-point in exact seconds.
    #[serde(with = "rational_ser")]
    pub asset_in: Seconds,
    /// Source out-point in exact seconds.
    #[serde(with = "rational_ser")]
    pub asset_out: Seconds,
    /// Playback rate relative to the source: timeline duration is
    /// `(asset_out - asset_in) / speed`. `1` is normal speed; a Kdenlive
    /// rate conform (e.g. 24 fps project over 29.97 fps media) is
    /// `project_rate / media_rate`. Never zero or negative.
    #[serde(with = "rational_ser")]
    pub speed: Seconds,
    /// Per-clip video effects, applied in order at export.
    #[serde(default)]
    pub effects: Vec<Effect>,
}

/// A resolved crop window, in percentages.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropWindow {
    /// Window x, as a percentage of the source width.
    pub x: f64,
    /// Window y, as a percentage of the source height.
    pub y: f64,
    /// Window width, as a percentage of the source width.
    pub w: f64,
    /// Window height, as a percentage of the source height.
    pub h: f64,
}

impl Effect {
    /// The crop window at clip-relative timeline `at`, sampled from the same
    /// [`crop_passes`] plan the exporter renders. `duration` matters at the
    /// tail: a key past the clip end is the final pass's endpoint, so the
    /// interpolation runs to the clip end, not to that key's own time.
    ///
    /// Before the head ramp the static window is returned (a head extension
    /// has no rendered frame there); after the last pass the final window is
    /// held by [`CropPass::window_at`]. A key exactly at `at` returns its own
    /// window even at the clip end, where no rendered pass starts: a
    /// split/trim there re-bases onto that key's size.
    pub fn crop_window_at(&self, at: Seconds, duration: Seconds) -> Option<CropWindow> {
        let Effect::Crop { x, y, w, h, keys } = self else {
            return None;
        };
        // A key exactly at the sampled time is the state at that instant. It
        // matters at the clip end: the renderer starts no pass for a key at
        // `duration`, but a split/trim landing there re-bases the right-hand
        // clip onto that key's own size.
        if let Some(key) = keys.iter().find(|key| key.at == at) {
            return Some(CropWindow {
                x: key.x,
                y: key.y,
                w: key.w,
                h: key.h,
            });
        }
        if at <= Seconds::from_integer(0) {
            return Some(CropWindow {
                x: *x,
                y: *y,
                w: *w,
                h: *h,
            });
        }
        crop_passes(self, duration)
            .iter()
            .rev()
            .find(|pass| pass.start <= at)
            .map(|pass| pass.window_at(at))
    }
}

/// One planned keyed-crop pass, in clip-relative timeline seconds. `x`/`y`
/// interpolate from `(x0, y0)` to `(x1, y1)` over `[start, end)` while `w`/`h`
/// stay constant: the renderer steps size at a key, it does not interpolate
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CropPass {
    /// Inclusive start on the clip-relative timeline.
    pub start: Seconds,
    /// Exclusive end on the clip-relative timeline.
    pub end: Seconds,
    /// Window x at `start`.
    pub x0: f64,
    /// Window y at `start`.
    pub y0: f64,
    /// Window x at `end`.
    pub x1: f64,
    /// Window y at `end`.
    pub y1: f64,
    /// Constant window width for the pass.
    pub w: f64,
    /// Constant window height for the pass.
    pub h: f64,
}

impl CropPass {
    /// The window at `at`, clamped to the pass. A caller sampling a point
    /// only needs the pass containing it, but clamping keeps an out-of-range
    /// sample honest instead of extrapolating.
    ///
    /// This is the **raw** plan window: between a key and a differently sized
    /// next key x/y can overhang the canvas. A caller that writes the window
    /// back as a key, renders the frame, or judges it in a CV check must run
    /// `clamp_crop_window`.
    pub fn window_at(&self, at: Seconds) -> CropWindow {
        let span = secs_f64(&(self.end - self.start));
        let fraction = if span > 0.0 {
            (secs_f64(&(at - self.start)) / span).clamp(0.0, 1.0)
        } else {
            1.0
        };
        CropWindow {
            x: self.x0 + (self.x1 - self.x0) * fraction,
            y: self.y0 + (self.y1 - self.y0) * fraction,
            w: self.w,
            h: self.h,
        }
    }
}

/// The keyed-crop pass plan the exporter renders and the CV checks sample.
/// Returns one pass for a static crop, otherwise a base→first-key head ramp,
/// one pass per key pair (constant size, interpolated x/y) and the last
/// window held to `duration`.
///
/// Keys are expected valid: `Effect::validation_error` rejects negatives and
/// non-increasing offsets before a project loads or saves, so this planner
/// debug-asserts that assumption (before sorting) instead of silently
/// dropping the head ramp. A key at/past `duration` never starts a pass: a
/// lone one leaves the base held for the whole clip, while one after an
/// in-range key is that final pass's endpoint, so the interpolation runs to
/// the clip end.
pub fn crop_passes(effect: &Effect, duration: Seconds) -> Vec<CropPass> {
    let Effect::Crop { x, y, w, h, keys } = effect else {
        return Vec::new();
    };
    let base = CropWindow {
        x: *x,
        y: *y,
        w: *w,
        h: *h,
    };
    let keys: Vec<&CropKey> = keys.iter().collect();
    let zero = Seconds::from_integer(0);
    debug_assert!(
        keys.iter().all(|key| key.at >= zero),
        "crop key before the clip head: validation must reject it"
    );
    debug_assert!(
        keys.windows(2).all(|pair| pair[0].at < pair[1].at),
        "crop keys must be strictly increasing: validation must reject it"
    );
    // Valid callers already hand us sorted keys; sorting here keeps a release
    // build with a corrupt in-memory effect from emitting passes out of order.
    let mut keys = keys;
    keys.sort_by_key(|key| key.at);
    keyed_passes(base, &keys, duration)
}

/// The actual plan over an ordered key slice. Kept separate from
/// [`crop_passes`] so the release-safe negative-start skip can be tested
/// without tripping the debug assertion above.
fn keyed_passes(base: CropWindow, keys: &[&CropKey], duration: Seconds) -> Vec<CropPass> {
    let zero = Seconds::from_integer(0);
    let Some(first) = keys.first() else {
        return vec![CropPass {
            start: zero,
            end: duration,
            x0: base.x,
            y0: base.y,
            x1: base.x,
            y1: base.y,
            w: base.w,
            h: base.h,
        }];
    };
    let mut passes = Vec::new();
    if first.at > zero {
        let end = first.at.min(duration);
        if end > zero {
            // A first key past the clip's end never arrives: the base holds.
            let (x1, y1) = if first.at <= duration {
                (first.x, first.y)
            } else {
                (base.x, base.y)
            };
            passes.push(CropPass {
                start: zero,
                end,
                x0: base.x,
                y0: base.y,
                x1,
                y1,
                w: base.w,
                h: base.h,
            });
        }
    }
    for (index, key) in keys.iter().enumerate() {
        // Defence in depth for a corrupt in-memory effect (validation runs at
        // load/save and at the edit boundary): never emit a negative trim.
        if key.at < zero || key.at >= duration {
            continue;
        }
        let end = keys
            .get(index + 1)
            .map(|next| next.at.min(duration))
            .unwrap_or(duration);
        if end <= key.at {
            continue;
        }
        let (x1, y1) = keys
            .get(index + 1)
            .map(|next| (next.x, next.y))
            .unwrap_or((key.x, key.y));
        passes.push(CropPass {
            start: key.at,
            end,
            x0: key.x,
            y0: key.y,
            x1,
            y1,
            w: key.w,
            h: key.h,
        });
    }
    passes
}

/// Pull a sampled window inside the frame on both axes. A pass keeps the
/// starting key's size while x/y interpolate toward a differently sized next
/// key, so the sampled rectangle can overhang the canvas; writing that window
/// back as a key would make `Effect::validation_error` reject the edit.
pub(crate) fn clamp_crop_window(window: CropWindow) -> CropWindow {
    CropWindow {
        x: window.x.clamp(0.0, (100.0 - window.w).max(0.0)),
        y: window.y.clamp(0.0, (100.0 - window.h).max(0.0)),
        w: window.w,
        h: window.h,
    }
}

/// The time within `pass` where the raw value moves from `from` to `to` and
/// crosses `cap`, if that landing is strictly inside the pass and before the
/// cut `at`. A pass that starts at the cap (or moves away from it) has no
/// crossing: the renderer is already clamped there.
fn cap_crossing_time(
    pass: &CropPass,
    from: f64,
    to: f64,
    cap: f64,
    at: Seconds,
) -> Option<Seconds> {
    if !(from <= cap && cap < to) {
        return None;
    }
    let span = secs_f64(&(pass.end - pass.start));
    let fraction = (cap - from) / (to - from);
    // x/y are f64 percentages at the ffmpeg boundary, so the crossing time is
    // too; the rational key offset is an approximation of that boundary
    // value, not a second source of truth for the interpolation.
    let time = Seconds::approximate_float(secs_f64(&pass.start) + span * fraction)?;
    (time > pass.start && time < at).then_some(time)
}

/// The frame boundary at and before `time`. Both are exact `Seconds`; the
/// caller never formats a decimal in between.
fn frame_bounds(time: Seconds, fps: Seconds) -> Option<(Seconds, Seconds)> {
    if fps <= Seconds::from_integer(0) {
        return None;
    }
    let scaled = checked_mul(&time, &fps)?;
    let floor = *scaled.floor().numer();
    let ceil = *scaled.ceil().numer();
    Some((
        checked_frames_to_seconds(floor, fps)?,
        checked_frames_to_seconds(ceil, fps)?,
    ))
}

/// One axis's keys for a copied pass. The pass boundary must land on the
/// action frame grid or the per-pass `fps` filter shifts the join. The last
/// frame before the crossing keeps its *raw* window (the un-cut renderer has
/// not clamped it yet); the first frame at/after carries the cap. Both keys
/// are exact rationals and the raw one is the value the whole render shows at
/// that frame, so every frame before the cut still matches.
fn axis_crossings(
    pass: &CropPass,
    at: Seconds,
    fps: Seconds,
    from: f64,
    to: f64,
    cap: f64,
    x_axis: bool,
) -> Vec<CropKey> {
    let Some(exact) = cap_crossing_time(pass, from, to, cap, at) else {
        return Vec::new();
    };
    let Some((floor, ceil)) = frame_bounds(exact, fps) else {
        return Vec::new();
    };
    let capped = |time: Seconds| {
        let window = clamp_crop_window(pass.window_at(time));
        CropKey {
            at: time,
            x: if x_axis { cap } else { window.x },
            y: if x_axis { window.y } else { cap },
            w: pass.w,
            h: pass.h,
        }
    };
    if floor == ceil {
        return (ceil < at).then(|| capped(ceil)).into_iter().collect();
    }
    let mut keys = Vec::new();
    // The pass-start key already carries the raw window when the crossing
    // falls in the first frame interval.
    if floor > pass.start && floor < at {
        let window = clamp_crop_window(pass.window_at(floor));
        keys.push(CropKey {
            at: floor,
            x: window.x,
            y: window.y,
            w: pass.w,
            h: pass.h,
        });
    }
    if ceil < at {
        keys.push(capped(ceil));
    }
    keys
}

/// Keys that pin a pass's clamped ramp before a left cut. A pass keeps its
/// starting key's `w`/`h` while x/y interpolate toward a differently sized
/// next key, so raw x/y can cross the `100 - w`/`100 - h` cap before the cut.
/// Without a key at that crossing the shortened pass ramps to a different
/// endpoint and frames before the cut no longer match the un-cut render.
/// `at` is excluded: the caller appends its own clamped cut endpoint.
fn cap_crossings(pass: &CropPass, at: Seconds, fps: Seconds) -> Vec<CropKey> {
    let cap_x = (100.0 - pass.w).max(0.0);
    let cap_y = (100.0 - pass.h).max(0.0);
    let mut keys = axis_crossings(pass, at, fps, pass.x0, pass.x1, cap_x, true);
    keys.extend(axis_crossings(
        pass, at, fps, pass.y0, pass.y1, cap_y, false,
    ));
    keys.sort_by_key(|key| key.at);
    // x and y can snap to the same frame; their windows agree there, so a
    // stable dedup keeps the list strictly increasing (dedup is load-bearing,
    // not a rounding afterthought).
    keys.dedup_by_key(|key| key.at);
    keys
}

/// The keys and cut endpoint a left cut writes for a keyed crop, sampled from
/// the **pre-cut** plan. Only the pass containing `at` is shortened, so only
/// that pass can need crossing keys; an earlier pass already ended where the
/// whole render ended it. `None` skips a static crop.
fn crop_cut_plan(
    effect: &Effect,
    at: Seconds,
    duration: Seconds,
    fps: Seconds,
) -> Option<(Vec<CropKey>, Option<CropWindow>)> {
    let Effect::Crop { keys, .. } = effect else {
        return None;
    };
    if keys.is_empty() {
        return None;
    }
    let crossings = crop_passes(effect, duration)
        .iter()
        .find(|pass| pass.start < at && at < pass.end)
        .map(|pass| cap_crossings(pass, at, fps))
        .unwrap_or_default();
    let endpoint = if keys.iter().any(|key| key.at == at) {
        None
    } else {
        effect.crop_window_at(at, duration).map(clamp_crop_window)
    };
    Some((crossings, endpoint))
}

impl Clip {
    /// Re-base crop keys after `removed` timeline seconds disappear from the
    /// head (negative grows it). The value at the new head becomes the key at
    /// 0, so a split or trim does not restart the animation from the old base.
    /// A static crop (no keys) stays static: turning its base window into a
    /// key would make it keyed, and a keyed crop cannot share a clip with
    /// another effect.
    ///
    /// `duration` is the *pre-cut* clip duration: callers have already
    /// adjusted `asset_in`, so `self.duration()` alone is too short and would
    /// compress a pass that ended at the old end. The explicit argument is
    /// intentional, not a compatibility shim: pre-cut sampling is a
    /// compile-time obligation at every call site.
    ///
    /// No cap-crossing keys are needed here: the right half's plan is the
    /// original plan shifted by `removed`, so raw x/y keep the same ramp and
    /// the renderer keeps clamping it. Only a *shortened* pass (a left cut)
    /// needs its crossing pinned.
    pub fn rebase_crop_keys(&mut self, removed: Seconds, duration: Seconds) {
        if removed == Seconds::from_integer(0) {
            return;
        }
        for effect in &mut self.effects {
            if matches!(effect, Effect::Crop { keys, .. } if keys.is_empty()) {
                continue;
            }
            let Some(value) = effect.crop_window_at(removed, duration) else {
                continue;
            };
            let value = clamp_crop_window(value);
            let Effect::Crop { keys, .. } = effect else {
                continue;
            };
            keys.retain(|key| key.at > removed);
            for key in keys.iter_mut() {
                key.at -= removed;
            }
            keys.push(CropKey {
                at: Seconds::from_integer(0),
                x: value.x,
                y: value.y,
                w: value.w,
                h: value.h,
            });
            keys.sort_by_key(|key| key.at);
        }
    }

    /// End the crop at `at` for the left half of a split/slice. `duration` is
    /// the *pre-cut* length. The cut's sampled window is appended as a key
    /// when no key sits exactly there, so the left half's last pass ends on
    /// the same window the right half re-bases to; keys after the cut are then
    /// dropped. Without the endpoint the final pass would hold the previous
    /// key and pop at the seam.
    ///
    /// The shortened pass crosses `100 - w`/`100 - h` before `at` in a
    /// shrinking size step: `cap_crossings` inserts frame-aligned keys there,
    /// so the left ramp keeps the un-cut render's shape frame for frame. Only
    /// the pass containing `at` is shortened; every earlier pass stays as the
    /// whole clip rendered it. The renderer still clamps; the keys only
    /// preserve the ramp the pre-cut plan had.
    ///
    /// `fps` is the planning rate (front-ends use `project.fps.unwrap_or(30)`;
    /// a no-fps project cannot export, so the fallback only keeps planning
    /// total). A synthesized crossing must land on the frame grid or the
    /// per-pass `fps` filter shifts every later frame.
    ///
    /// The explicit `duration` is intentional, not a compatibility shim:
    /// every caller must say which length the cut was sampled from, or a pass
    /// that ended at the old tail is compressed into the new one.
    pub fn truncate_crop_keys(&mut self, at: Seconds, duration: Seconds, fps: Seconds) {
        if at <= Seconds::from_integer(0) {
            return; // no left half to keep: do not collapse a head ramp at 0
        }
        for effect in &mut self.effects {
            let Some((crossings, endpoint)) = crop_cut_plan(effect, at, duration, fps) else {
                continue;
            };
            let Effect::Crop { keys, .. } = effect else {
                continue;
            };
            keys.extend(crossings);
            if let Some(value) = endpoint {
                keys.push(CropKey {
                    at,
                    x: value.x,
                    y: value.y,
                    w: value.w,
                    h: value.h,
                });
            }
            keys.retain(|key| key.at <= at);
            keys.sort_by_key(|key| key.at);
            keys.dedup_by_key(|key| key.at);
        }
    }

    /// The left half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[asset_in, source_at(cut))`, crop tail cut with the
    /// pre-cut `duration` at `fps`. One helper so paste/insert/split cannot
    /// leave the left half stretching its last pass.
    pub(crate) fn split_left_at(&self, cut: Seconds, duration: Seconds, fps: Seconds) -> Clip {
        let mut left = Clip {
            asset_out: self.source_at(cut),
            ..self.clone()
        };
        left.truncate_crop_keys(cut, duration, fps);
        left
    }

    /// The right half of a cut at clip-relative `cut`: same id and effects,
    /// source span `[source_at(cut), asset_out)`, crop re-based onto the cut.
    /// Callers that need a fresh id overwrite it after cloning.
    pub(crate) fn split_right_at(&self, cut: Seconds, duration: Seconds) -> Clip {
        let mut right = Clip {
            asset_in: self.source_at(cut),
            ..self.clone()
        };
        right.rebase_crop_keys(cut, duration);
        right
    }

    /// Scale key offsets after a retime. `ratio` is old duration / new
    /// duration, so material that was at timeline `t` stays at the same
    /// source frame.
    pub fn scale_crop_keys(&mut self, ratio: Seconds) {
        if ratio <= Seconds::from_integer(0) {
            return;
        }
        for effect in &mut self.effects {
            if let Effect::Crop { keys, .. } = effect {
                for key in keys.iter_mut() {
                    key.at *= ratio;
                }
            }
        }
    }

    /// A normal-speed clip (`speed = 1`) with no effects.
    pub fn new(id: u32, asset: u32, asset_in: Seconds, asset_out: Seconds) -> Self {
        Self {
            id,
            asset,
            asset_in,
            asset_out,
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
        }
    }

    /// The source span the clip reads, before the speed factor.
    pub fn source_duration(&self) -> Seconds {
        self.asset_out - self.asset_in
    }

    /// The timeline span the clip occupies (source scaled by `speed`).
    pub fn duration(&self) -> Seconds {
        self.source_duration() / self.speed
    }

    /// [`Clip::duration`] with checked arithmetic: `None` when the source
    /// span or the division by `speed` exceeds the exact rational. A clip can
    /// be *validated* (its reduced duration fits) yet still make the raw
    /// subtraction overflow on a large common denominator — an extreme rate
    /// leaves asset bounds like `1 - 1/M`.
    pub(crate) fn checked_duration(&self) -> Option<Seconds> {
        checked_div(&checked_sub(&self.asset_out, &self.asset_in)?, &self.speed)
    }

    /// Source time at a timeline offset inside the clip (timeline →
    /// source). Edits move in timeline time but `asset_in/out` live in
    /// source time, so crossing that boundary scales by `speed`.
    pub fn source_at(&self, timeline_offset: Seconds) -> Seconds {
        source_time(self.asset_in, self.speed, timeline_offset)
    }

    /// Timeline offset of a source time inside the clip (source →
    /// timeline) — the inverse of [`Clip::source_at`].
    pub fn timeline_offset_of(&self, source: Seconds) -> Seconds {
        offset_of_source(self.asset_in, self.speed, source)
    }
}

/// Source time at a timeline offset, given a span's `asset_in` and `speed` —
/// the one definition of the timeline↔source boundary. A `Clip` calls this;
/// so does a recorded `FrameSource`, which has no `Clip` to ask.
pub fn source_time(asset_in: Seconds, speed: Seconds, timeline_offset: Seconds) -> Seconds {
    asset_in + timeline_offset * speed
}

/// The inverse of [`source_time`]: a source time's offset from the span start.
pub fn offset_of_source(asset_in: Seconds, speed: Seconds, source: Seconds) -> Seconds {
    (source - asset_in) / speed
}

/// Absolute timeline position of `clip`'s `source` time, across tracks.
/// One helper so the annotation resolver and the model agree.
pub fn clip_position(tracks: &[Track], clip: u32, source: Seconds) -> Option<Seconds> {
    for track in tracks {
        for (index, segment) in track.segments.iter().enumerate() {
            if let Segment::Clip(c) = segment
                && c.id == clip
            {
                return Some(track.start_of(index) + c.timeline_offset_of(source));
            }
        }
    }
    None
}

/// A stretch of nothing: black + silence. Leading, interior, and
/// trailing space are all just Gap segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Gap {
    /// Length of the gap in exact seconds.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
}

/// Where one side of a transition comes from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum TransitionSource {
    /// A trimmed span of a pooled asset, in source seconds. Rendered into
    /// `dur` of timeline, so the side's rate is implied by the span.
    Clip {
        /// Id of the pooled asset.
        asset: u32,
        /// Source in-point in exact seconds.
        #[serde(with = "rational_ser")]
        src_in: Seconds,
        /// Source out-point in exact seconds.
        #[serde(with = "rational_ser")]
        src_out: Seconds,
        /// The neighbour's effects, copied when the side was built and kept in
        /// sync when the neighbour's list changes: the transition renders that
        /// neighbour's material, effects included.
        #[serde(default)]
        effects: Vec<Effect>,
    },
    /// Generated black — toward a gap or the timeline edge.
    Black,
}

impl TransitionSource {
    /// The pooled asset this side reads, if it is a clip side.
    pub fn asset(&self) -> Option<u32> {
        match self {
            TransitionSource::Clip { asset, .. } => Some(*asset),
            TransitionSource::Black => None,
        }
    }
}

/// The crossfade shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransitionKind {
    /// `xfade=transition=fade` — blend the outgoing side into the incoming.
    Dissolve,
    /// `xfade=transition=fadeblack` — fade through black.
    FadeBlack,
}

/// A transition between two source sides, occupying `dur` of timeline. It
/// *owns* both source spans (as a clip owns its own), so it never dangles
/// when neighbours change. A transition needs at least one clip side —
/// black↔black is meaningless.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Transition {
    /// Segment id, unique within the sequence.
    pub id: u32,
    /// Blend length in exact seconds.
    #[serde(with = "rational_ser")]
    pub dur: Seconds,
    /// Visual blend kind.
    pub kind: TransitionKind,
    /// Outgoing (left) side.
    pub a: TransitionSource,
    /// Incoming (right) side.
    pub b: TransitionSource,
}

/// One entry in a track's sequence: a clip, a gap, or a blend.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Segment {
    /// Playable media.
    Clip(Clip),
    /// Black + silence.
    Gap(Gap),
    /// A crossfade between its neighbours.
    Transition(Transition),
}

impl Segment {
    /// The segment's timeline length in seconds.
    pub fn duration(&self) -> Seconds {
        match self {
            Segment::Clip(c) => c.duration(),
            Segment::Gap(g) => g.duration,
            Segment::Transition(t) => t.dur,
        }
    }

    /// [`Segment::duration`], or `None` if the arithmetic would overflow.
    /// `validate` sums with this: a hand-edited project (a speed near zero, an
    /// extreme span) must be rejected, not panic the caller.
    pub(crate) fn checked_duration(&self) -> Option<Seconds> {
        match self {
            Segment::Clip(c) => c.checked_duration(),
            Segment::Gap(g) => Some(g.duration),
            Segment::Transition(t) => Some(t.dur),
        }
    }
}

/// One track: a kind, a mute flag, and a back-to-back sequence of segments.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    /// Picture or sound.
    pub kind: TrackKind,
    /// A muted track contributes nothing to the mix. Defaults to `false` so
    /// a track written before this field existed still parses.
    #[serde(default)]
    pub muted: bool,
    /// The segments, in playback order.
    pub segments: Vec<Segment>,
}

impl Track {
    /// A new, empty track of `kind`.
    pub fn new(kind: TrackKind) -> Self {
        Self {
            kind,
            muted: false,
            segments: Vec::new(),
        }
    }

    /// Total duration: the sum of segment durations.
    pub fn end(&self) -> Seconds {
        self.segments
            .iter()
            .fold(Seconds::from_integer(0), |acc, s| acc + s.duration())
    }

    /// Start time of the segment at `index` (prefix sum of durations).
    pub fn start_of(&self, index: usize) -> Seconds {
        self.segments
            .iter()
            .take(index)
            .fold(Seconds::from_integer(0), |acc, s| acc + s.duration())
    }

    /// [`Track::end`] with checked arithmetic: `None` when a partial sum
    /// can't be represented. A validated track is always representable, but
    /// an edit's *intermediate* track can hold durations (a one-frame
    /// transition at an extreme fps) whose exact prefix sum exceeds
    /// `Ratio<i64>` even though the final total reduces. Refuse, never panic.
    pub(crate) fn checked_end(&self) -> Option<Seconds> {
        self.segments
            .iter()
            .try_fold(Seconds::from_integer(0), |acc, s| {
                checked_add(&acc, &s.checked_duration()?)
            })
    }

    /// [`Track::start_of`] with checked arithmetic.
    pub(crate) fn checked_start_of(&self, index: usize) -> Option<Seconds> {
        self.segments
            .iter()
            .take(index)
            .try_fold(Seconds::from_integer(0), |acc, s| {
                checked_add(&acc, &s.checked_duration()?)
            })
    }

    /// Index of the segment containing `t` (start ≤ t < end).
    pub fn index_at(&self, t: Seconds) -> Option<usize> {
        let mut acc = Seconds::from_integer(0);
        for (i, s) in self.segments.iter().enumerate() {
            let end = acc + s.duration();
            if acc <= t && t < end {
                return Some(i);
            }
            acc = end;
        }
        None
    }

    /// The clip segment containing `t`, if any.
    pub fn clip_at(&self, t: Seconds) -> Option<&Clip> {
        let i = self.index_at(t)?;
        match &self.segments[i] {
            Segment::Clip(c) => Some(c),
            Segment::Gap(_) | Segment::Transition(_) => None,
        }
    }

    /// Index of the clip segment with the given id.
    pub fn clip_index(&self, id: u32) -> Option<usize> {
        self.segments
            .iter()
            .position(|s| matches!(s, Segment::Clip(c) if c.id == id))
    }
}

/// A stack of tracks. Each track is an independent sequence; the timeline's
/// length is the longest one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    /// Tracks in stacking order (video layers bottom→top).
    pub tracks: Vec<Track>,
}

impl Default for Timeline {
    fn default() -> Self {
        Self::new()
    }
}

impl Timeline {
    /// A timeline with one empty video track.
    pub fn new() -> Self {
        Self {
            tracks: vec![Track::new(TrackKind::Video)],
        }
    }

    /// Slice the whole timeline to `[start, end)`. Clips are trimmed at the
    /// source level (speed included); gaps are shortened; a transition must
    /// be wholly inside the range. Every track is padded to the range length
    /// so an export of the slice has exactly `end - start` seconds.
    pub fn slice_range(&self, start: Seconds, end: Seconds) -> Result<Timeline, TimelineError> {
        if end <= start {
            return Err(TimelineError::Corrupt("empty slice range".into()));
        }
        let length = end - start;
        let mut tracks = Vec::with_capacity(self.tracks.len());
        for track in &self.tracks {
            let mut segments = Vec::new();
            let mut acc = Seconds::from_integer(0);
            for seg in &track.segments {
                let seg_end = acc + seg.duration();
                let take_start = if start > acc { start } else { acc };
                let take_end = if end < seg_end { end } else { seg_end };
                if take_start < take_end {
                    match seg {
                        Segment::Gap(_g) => segments.push(Segment::Gap(Gap {
                            duration: take_end - take_start,
                        })),
                        Segment::Clip(c) => {
                            let mut c = c.clone();
                            // Both ends are measured from the original start.
                            let in0 = c.asset_in;
                            c.asset_in = source_time(in0, c.speed, take_start - acc);
                            c.asset_out = source_time(in0, c.speed, take_end - acc);
                            if c.asset_out > c.asset_in {
                                segments.push(Segment::Clip(c));
                            }
                        }
                        Segment::Transition(tr) => {
                            if take_start != acc || take_end != seg_end {
                                return Err(TimelineError::Corrupt(
                                    "slice cuts through a transition".into(),
                                ));
                            }
                            segments.push(Segment::Transition(tr.clone()));
                        }
                    }
                }
                acc = seg_end;
            }
            let used: Seconds = segments.iter().map(Segment::duration).sum();
            if used < length {
                segments.push(Segment::Gap(Gap {
                    duration: length - used,
                }));
            }
            tracks.push(Track {
                kind: track.kind,
                muted: track.muted,
                segments,
            });
        }
        Ok(Timeline { tracks })
    }

    /// Track at `ti` (by position — the stacking order).
    pub fn track(&self, ti: usize) -> Option<&Track> {
        self.tracks.get(ti)
    }

    /// Track at `ti`, mutably.
    pub fn track_mut(&mut self, ti: usize) -> Option<&mut Track> {
        self.tracks.get_mut(ti)
    }

    /// All video tracks, in stacking order.
    pub fn video_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Video)
    }

    /// All audio tracks, in stacking order.
    pub fn audio_tracks(&self) -> impl Iterator<Item = &Track> {
        self.tracks.iter().filter(|t| t.kind == TrackKind::Audio)
    }

    /// Append a track of `kind`; returns its index.
    pub fn add_track(&mut self, kind: TrackKind) -> usize {
        self.tracks.push(Track::new(kind));
        self.tracks.len() - 1
    }

    /// The first video track. Editing still assumes a single video track
    /// until the ops take an explicit index (M4 step 2).
    pub fn video_track(&self) -> Option<&Track> {
        self.video_tracks().next()
    }

    /// The first video track, mutably.
    pub fn video_track_mut(&mut self) -> Option<&mut Track> {
        self.tracks.iter_mut().find(|t| t.kind == TrackKind::Video)
    }

    /// End of the timeline (across all tracks).
    pub fn end(&self) -> Seconds {
        self.tracks
            .iter()
            .map(|t| t.end())
            .max()
            .unwrap_or_else(|| Seconds::from_integer(0))
    }

    /// Remove a clip by id, searching all tracks.
    pub fn remove_clip(&mut self, id: u32) -> Result<(), TimelineError> {
        for track in &mut self.tracks {
            if let Some(i) = track.clip_index(id) {
                track.segments.remove(i);
                return Ok(());
            }
        }
        Err(TimelineError::ClipNotFound(id))
    }

    /// Structural sanity: at least one video track, positive spans and
    /// gaps. Valid asset refs are the PROJECT's job (it owns the pool).
    /// Overlaps are unrepresentable.
    pub fn validate(&self) -> Result<(), TimelineError> {
        if self.video_tracks().next().is_none() {
            return Err(TimelineError::NoVideoTrack);
        }
        let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
        for (ti, track) in self.tracks.iter().enumerate() {
            // Each segment's own invariants first: a zero `speed` must not
            // reach the length arithmetic below (it divides by it).
            for (si, seg) in track.segments.iter().enumerate() {
                let bad =
                    |what: &str| TimelineError::Corrupt(format!("track {ti} segment {si}: {what}"));
                match seg {
                    Segment::Clip(c) => {
                        if c.asset_out <= c.asset_in {
                            return Err(bad("clip has a non-positive source span"));
                        }
                        if c.speed <= Seconds::from_integer(0) {
                            return Err(bad("clip has a non-positive speed"));
                        }
                        if let Some(why) = c.effects.iter().find_map(Effect::validation_error) {
                            return Err(bad(why));
                        }
                    }
                    Segment::Gap(g) => {
                        if g.duration <= Seconds::from_integer(0) {
                            return Err(bad("gap has a non-positive duration"));
                        }
                    }
                    Segment::Transition(t) => {
                        if track.kind != TrackKind::Video {
                            return Err(bad("a transition is on an audio track"));
                        }
                        if t.dur <= Seconds::from_integer(0) {
                            return Err(bad("transition has a non-positive duration"));
                        }
                        if t.a.asset().is_none() && t.b.asset().is_none() {
                            return Err(bad("transition has no clip side"));
                        }
                        for side in [&t.a, &t.b] {
                            if let TransitionSource::Clip {
                                src_in,
                                src_out,
                                effects,
                                ..
                            } = side
                            {
                                if src_out <= src_in {
                                    return Err(bad(
                                        "transition side has a non-positive source span",
                                    ));
                                }
                                if let Some(why) = effects.iter().find_map(Effect::validation_error)
                                {
                                    return Err(bad(why));
                                }
                            }
                        }
                    }
                }
            }
            // Now the length. The durations and their sum are exact rationals,
            // so a hand-edited value that overflows either is corrupt — not
            // "long", and certainly not a panic.
            let mut end = Seconds::from_integer(0);
            for (si, seg) in track.segments.iter().enumerate() {
                let Some(d) = seg.checked_duration() else {
                    return Err(TimelineError::Corrupt(format!(
                        "track {ti} segment {si}: duration overflows"
                    )));
                };
                end = checked_add(&end, &d).ok_or_else(|| {
                    TimelineError::Corrupt(format!("track {ti}: length overflows"))
                })?;
            }
            if end > limit {
                // Not "corrupt": an edit simply asked for too much.
                return Err(TimelineError::TooLong {
                    len: format_seconds(&end),
                    limit: MAX_TIMELINE_SECONDS,
                });
            }
        }
        Ok(())
    }
}

/// Format helper re-exported for op descriptions.
#[allow(unused_imports)]
use format_seconds as _fmt_unused;

#[cfg(test)]
mod tests;
