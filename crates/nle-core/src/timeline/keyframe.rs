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

/// Default soft-edge width for a matte, as a percentage of its radius.
pub const MATTE_FEATHER_DEFAULT: f64 = 10.0;

/// Soft elliptical matte parameters: percentages of the picture at this
/// point in the chain, like `crop`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MatteParams {
    /// Ellipse window x, as a percentage of the picture width.
    pub x: f64,
    /// Ellipse window y, as a percentage of the picture height.
    pub y: f64,
    /// Ellipse window width, as a percentage of the picture width.
    pub w: f64,
    /// Ellipse window height, as a percentage of the picture height.
    pub h: f64,
    /// Soft edge width, as a percentage of the ellipse radius (0 = hard).
    pub feather: f64,
}

impl MatteParams {
    /// Bounds error for this matte snapshot, or `None` when valid.
    pub fn validation_error(&self) -> Option<&'static str> {
        if ![self.x, self.y, self.w, self.h, self.feather]
            .iter()
            .all(|v| v.is_finite())
        {
            return Some("effect parameter is non-finite");
        }
        let window_bad = self.x < 0.0
            || self.y < 0.0
            || self.w <= 0.0
            || self.h <= 0.0
            || self.x + self.w > 100.0
            || self.y + self.h > 100.0;
        if window_bad {
            Some("matte x/y/w/h must fit 0..=100 with a positive window")
        } else if !(0.0..=100.0).contains(&self.feather) {
            Some("matte feather must be 0..=100")
        } else {
            None
        }
    }
}

/// Lower bound for the `eq` temperature control, in Kelvin.
pub const EQ_TEMPERATURE_MIN: f64 = 1000.0;
/// Neutral `eq` temperature, in Kelvin.
pub const EQ_TEMPERATURE_NEUTRAL: f64 = 6500.0;
/// Upper bound for the `eq` temperature control, in Kelvin.
pub const EQ_TEMPERATURE_MAX: f64 = 40000.0;

fn default_temperature() -> f64 {
    EQ_TEMPERATURE_NEUTRAL
}

/// `eq` parameters: ffmpeg `eq` units plus colour temperature, green/magenta
/// tint and tonal shadow/highlight controls.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqParams {
    /// Brightness fraction, −1..1.
    pub brightness: f64,
    /// Contrast fraction.
    pub contrast: f64,
    /// Saturation fraction.
    pub saturation: f64,
    /// White balance in Kelvin, 1000..=40000, neutral 6500.
    #[serde(default = "default_temperature")]
    pub temperature: f64,
    /// Green↔magenta balance, −1..=1 (positive = magenta), neutral 0.
    #[serde(default)]
    pub tint: f64,
    /// Highlight tonal recovery/boost, −1..=1, neutral 0.
    #[serde(default)]
    pub highlights: f64,
    /// Shadow tonal lift/crush, −1..=1, neutral 0.
    #[serde(default)]
    pub shadows: f64,
}

impl Default for EqParams {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            saturation: 1.0,
            temperature: EQ_TEMPERATURE_NEUTRAL,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
        }
    }
}

impl EqParams {
    /// Bounds error for these parameters, preserving the per-field message.
    pub fn validation_error(&self) -> Option<&'static str> {
        let checks = [
            (
                (-1.0..=1.0).contains(&self.brightness),
                "eq brightness must be -1..=1",
            ),
            (
                (-1000.0..=1000.0).contains(&self.contrast),
                "eq contrast must be -1000..=1000",
            ),
            (
                (0.0..=3.0).contains(&self.saturation),
                "eq saturation must be 0..=3",
            ),
            (
                (EQ_TEMPERATURE_MIN..=EQ_TEMPERATURE_MAX).contains(&self.temperature),
                "eq temperature must be 1000..=40000",
            ),
            ((-1.0..=1.0).contains(&self.tint), "eq tint must be -1..=1"),
            (
                (-1.0..=1.0).contains(&self.highlights),
                "eq highlights must be -1..=1",
            ),
            (
                (-1.0..=1.0).contains(&self.shadows),
                "eq shadows must be -1..=1",
            ),
        ];
        checks
            .into_iter()
            .find_map(|(ok, why)| (!ok).then_some(why))
    }
}

/// LUT parameters: the 3D LUT file path (discrete — no crossfade in v1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LutParams {
    /// Path to the 3D LUT file.
    pub path: String,
}

/// Which plane of an image-matte mask image carries the mask.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum ImageMatteChannel {
    /// Luma/grayscale mask: white keeps, black hides.
    #[default]
    Luma,
    /// Alpha channel: opaque keeps, transparent hides.
    Alpha,
}

impl ImageMatteChannel {
    /// Stable spelling used by the CLI and project JSON.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Luma => "luma",
            Self::Alpha => "alpha",
        }
    }
}

/// Image/bitmap matte parameters: mask image path plus channel/polarity
/// (discrete changes hold between keys).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ImageMatteParams {
    /// Path to the mask image file.
    pub path: String,
    /// Mask image plane (`luma` default, or `alpha`).
    #[serde(default)]
    pub channel: ImageMatteChannel,
    /// Invert the mask polarity (white hides, black keeps).
    #[serde(default)]
    pub invert: bool,
}

impl ImageMatteParams {
    /// Static defaults: luma channel, non-inverted.
    pub fn new(path: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            channel: ImageMatteChannel::Luma,
            invert: false,
        }
    }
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
/// The matte keyframe alias (`P = MatteParams`).
pub type MatteKey = Keyframe<MatteParams>;
/// The `eq` keyframe alias (`P = EqParams`).
pub type EqKey = Keyframe<EqParams>;
/// The LUT keyframe alias (`P = LutParams`).
pub type LutKey = Keyframe<LutParams>;
/// The image-matte keyframe alias (`P = ImageMatteParams`).
pub type ImageMatteKey = Keyframe<ImageMatteParams>;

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
    /// Resolved matte window and feather.
    Matte(MatteParams),
    /// Resolved `eq` values.
    Eq(EqParams),
    /// Resolved image-matte path.
    ImageMatte(ImageMatteParams),
    /// Resolved LUT path.
    Lut(LutParams),
}

impl ResolvedEffect {
    /// The short kind name (`crop`, `scale`, `offset`, `matte`, `eq`, `lut`).
    pub fn kind(&self) -> &'static str {
        match self {
            ResolvedEffect::Crop(_) => "crop",
            ResolvedEffect::Scale(_) => "scale",
            ResolvedEffect::Offset(_) => "offset",
            ResolvedEffect::Matte(_) => "matte",
            ResolvedEffect::Eq(_) => "eq",
            ResolvedEffect::ImageMatte(_) => "image-matte",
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
            ResolvedEffect::Matte(m) => Effect::matte(m.x, m.y, m.w, m.h, m.feather),
            ResolvedEffect::Eq(e) => Effect::Eq {
                brightness: e.brightness,
                contrast: e.contrast,
                saturation: e.saturation,
                temperature: e.temperature,
                tint: e.tint,
                highlights: e.highlights,
                shadows: e.shadows,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            },
            ResolvedEffect::ImageMatte(m) => {
                Effect::image_matte_with(m.path.clone(), m.channel, m.invert)
            }
            ResolvedEffect::Lut(l) => Effect::lut(l.path.clone()),
        }
    }
}
