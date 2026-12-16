//! Generalized effect keyframes: one `Keyframe<P>` shape shared by every
//! effect kind, with typed per-kind parameter snapshots.
//!
//! The parameter struct is flattened in JSON, so a crop key still serializes
//! as `{ "at": "…", "ease": "…", "x": …, "y": …, "w": …, "h": … }`; every
//! other kind uses the same `at`/`ease` fields with its own parameters.
//! `Keyframe<P>` derefs to its params so existing `key.x`-style reads keep
//! working while the generic resolution code stays kind-agnostic.

use std::ops::{Deref, DerefMut};

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, rational_ser};

use super::effects::Ease;

/// Closed height rungs for authoring crop keyframes. This is deliberately
/// only a front-end restriction: removing the list later accepts any valid
/// height without a schema change.
pub const CROP_RUNGS: &[f64] = &[20.0, 25.0, 33.0, 40.0, 50.0, 60.0, 66.0, 75.0, 80.0, 100.0];

/// One keyframe: an authored clip-relative time, the ease shaping the move
/// ending at it, and a typed parameter snapshot.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Keyframe<P> {
    /// Clip-relative timeline time of the key (after speed), in seconds.
    #[serde(with = "rational_ser")]
    pub at: Seconds,
    /// Ease shaping the move ending at this key. Defaults to linear.
    #[serde(default, skip_serializing_if = "Ease::is_linear")]
    pub ease: Ease,
    /// The parameter snapshot at this key (flattened in JSON).
    #[serde(flatten)]
    pub params: P,
}

impl<P> Keyframe<P> {
    /// Build a keyframe from its time, ease and parameter snapshot.
    pub fn new(at: Seconds, ease: Ease, params: P) -> Self {
        Self { at, ease, params }
    }
}

impl<P> Deref for Keyframe<P> {
    type Target = P;

    fn deref(&self) -> &P {
        &self.params
    }
}

impl<P> DerefMut for Keyframe<P> {
    fn deref_mut(&mut self) -> &mut P {
        &mut self.params
    }
}

/// Crop-window parameters, as percentages of the picture at this point in
/// the chain: `x`/`y` are the top-left corner, `w`/`h` the window size.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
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

impl CropWindow {
    /// The nearest allowed height that still fits below `y`, for an
    /// authoring path. `None` when no rung fits.
    pub fn snapped_h(&self) -> Option<f64> {
        CROP_RUNGS
            .iter()
            .copied()
            .filter(|rung| *rung <= 100.0 - self.y)
            .min_by(|a, b| (a - self.h).abs().total_cmp(&(b - self.h).abs()))
    }
}

/// Scale parameters: percentages of the current picture size (100 = same).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ScaleParams {
    /// Width, as a percentage of the current picture width.
    pub w: f64,
    /// Height, as a percentage of the current picture height.
    pub h: f64,
}

/// Offset parameters: percentages of the distance to the canvas edge.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct OffsetParams {
    /// Horizontal move, as a percentage of the distance to the edge.
    pub x: f64,
    /// Vertical move, as a percentage of the distance to the edge.
    pub y: f64,
}

/// `eq` parameters, in ffmpeg `eq` units (neutral 0 / 1 / 1).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqParams {
    /// Brightness fraction, −1..1.
    pub brightness: f64,
    /// Contrast fraction.
    pub contrast: f64,
    /// Saturation fraction.
    pub saturation: f64,
}

/// LUT parameters: the 3D LUT file path (discrete — no crossfade in v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LutParams {
    /// Path to the 3D LUT file.
    pub path: String,
}

impl Keyframe<CropWindow> {
    /// Build a crop keyframe from its flat fields (the authored CLI spelling).
    pub fn of(at: Seconds, x: f64, y: f64, w: f64, h: f64, ease: Ease) -> Self {
        Self::new(at, ease, CropWindow { x, y, w, h })
    }

    /// The nearest allowed height rung that fits below this key's `y`.
    pub fn snapped_h(&self) -> Option<f64> {
        self.params.snapped_h()
    }
}

/// The crop keyframe alias (`P = CropWindow`).
pub type CropKey = Keyframe<CropWindow>;
/// The scale keyframe alias (`P = ScaleParams`).
pub type ScaleKey = Keyframe<ScaleParams>;
/// The offset keyframe alias (`P = OffsetParams`).
pub type OffsetKey = Keyframe<OffsetParams>;
/// The `eq` keyframe alias (`P = EqParams`).
pub type EqKey = Keyframe<EqParams>;
/// The LUT keyframe alias (`P = LutParams`).
pub type LutKey = Keyframe<LutParams>;

/// One effect's parameters resolved at a clip-local time. This is the closed
/// counterpart of [`super::effects::Effect`]: every kind has a static or
/// interpolated snapshot, without key lists or an origin.
#[derive(Debug, Clone, PartialEq)]
pub enum ResolvedEffect {
    /// Resolved crop window.
    Crop(CropWindow),
    /// Resolved scale percentages.
    Scale(ScaleParams),
    /// Resolved offset percentages.
    Offset(OffsetParams),
    /// Resolved `eq` values.
    Eq(EqParams),
    /// Resolved LUT path.
    Lut(LutParams),
}

impl ResolvedEffect {
    /// The short kind name (`crop`, `scale`, `offset`, `eq`, `lut`).
    pub fn kind(&self) -> &'static str {
        match self {
            ResolvedEffect::Crop(_) => "crop",
            ResolvedEffect::Scale(_) => "scale",
            ResolvedEffect::Offset(_) => "offset",
            ResolvedEffect::Eq(_) => "eq",
            ResolvedEffect::Lut(_) => "lut",
        }
    }

    /// Lower this resolved snapshot to a static [`super::effects::Effect`]
    /// (empty keys, zero origin) — useful for the existing static chain and
    /// checks.
    pub fn to_effect(&self) -> super::effects::Effect {
        use super::effects::Effect;
        match self {
            ResolvedEffect::Crop(w) => Effect::crop(w.x, w.y, w.w, w.h),
            ResolvedEffect::Scale(s) => Effect::scale(s.w, s.h),
            ResolvedEffect::Offset(o) => Effect::offset(o.x, o.y),
            ResolvedEffect::Eq(e) => Effect::eq(e.brightness, e.contrast, e.saturation),
            ResolvedEffect::Lut(l) => Effect::lut(l.path.clone()),
        }
    }
}
