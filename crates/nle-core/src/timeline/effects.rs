//! Per-clip video effects: the typed chain, its geometry tracker, and the
//! generalized keyframe resolution.

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, rational_ser};

use super::MAX_TIMELINE_SECONDS;
use super::crop::{interpolate_eased, linear_fraction};
use super::geometry::{EffectGeometry, Picture, crop_content, offset_content, scale_content};
use super::keyframe::{
    CropKey, CropWindow, EQ_TEMPERATURE_NEUTRAL, EqKey, EqParams, Keyframe, LutKey, LutParams,
    OffsetKey, OffsetParams, ResolvedEffect, ScaleKey, ScaleParams,
};

/// How a key's move is shaped between the previous key (or the static base)
/// and this key.
///
/// The ease belongs to the **destination** key: it shapes the move *ending* at
/// that key. The head ramp (static base to the first key) therefore uses the
/// first key's ease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Constant speed: the historical exact-rational ramp.
    #[default]
    Linear,
    /// Smoothstep: `t*t*(3-2t)`, with a zero-slope start and end.
    Smoothstep,
}

impl Ease {
    /// Is this the linear (historical, exact-rational) ramp?
    pub fn is_linear(&self) -> bool {
        matches!(self, Ease::Linear)
    }

    /// The ratio of the ramp's peak speed to its average (`|x1-x0|/span`).
    /// Smoothstep peaks at `1.5` in the middle; a check that bounds the
    /// average rate must multiply by this, or a fast eased pan passes.
    pub fn peak_rate_factor(self) -> f64 {
        match self {
            Ease::Linear => 1.0,
            Ease::Smoothstep => 1.5,
        }
    }
}

/// Serde default for an authored origin that predates the field (or for a
/// static effect that never carried one).
fn zero_seconds() -> Seconds {
    Seconds::from_integer(0)
}

/// Skip a zero origin in saved files; the derived `Default` equivalent keeps
/// hand-written and old projects readable.
fn is_zero_seconds(value: &Seconds) -> bool {
    *value == Seconds::from_integer(0)
}

fn default_eq_temperature() -> f64 {
    EQ_TEMPERATURE_NEUTRAL
}

/// A per-clip video effect, applied in export after the retime and before
/// the geometry normalize. Typed (not raw ffmpeg fragments) so it stays
/// serializable and safe to hand to the graph. Every kind is static by
/// default (its base fields) and may carry keyframes; `origin` is the
/// authored-line origin relative to the clip's visible head, advanced by a
/// split/trim-in instead of rewriting the keys.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[rustfmt::skip] pub enum Effect {
    /// A crop window, as percentages of the picture at this point in the
    /// chain: `x`/`y` are the top-left corner, `w`/`h` the window size. The kept picture stays where
    /// it is; the surrounding strips become transparent, so an upper track
    /// shows through them (black when nothing is below).
    Crop {
        /// Crop window x, as a percentage of the source width.
        x: f64,
        /// Crop window y, as a percentage of the source height.
        y: f64,
        /// Crop window width, as a percentage of the source width.
        w: f64,
        /// Crop window height, as a percentage of the source height.
        h: f64,
        /// Keyframes at authored clip-relative timeline seconds. Empty means
        /// a static window using the fields above.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<CropKey>,
        /// Authored-line origin relative to the clip's visible head. A split
        /// or trim-in advances it instead of rewriting the keys, so both
        /// halves keep the same authored ramp; sampling and rendering use
        /// `local time + origin`.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
    /// `scale`, as percentages of the picture at this point in the chain
    /// (100 = unchanged). Below 100% it shrinks about its centre and pads
    /// transparently, so a lower track shows through; above 100% is a zoom.
    Scale {
        /// Width, as a percentage of the current picture width.
        w: f64,
        /// Height, as a percentage of the current picture height.
        h: f64,
        /// Keyframes at authored clip-relative timeline seconds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<ScaleKey>,
        /// Authored-line origin relative to the clip's visible head.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
    /// `offset`, as percentages of the distance from the picture's current
    /// position to the edge: `x` moves right (negative left), `y` moves down
    /// (negative up). 0 is no move and ±100 puts it fully off-screen; the
    /// vacated area is transparent, so a lower track shows through.
    Offset {
        /// Horizontal move, as a percentage of the distance to the edge.
        x: f64,
        /// Vertical move, as a percentage of the distance to the edge.
        y: f64,
        /// Keyframes at authored clip-relative timeline seconds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<OffsetKey>,
        /// Authored-line origin relative to the clip's visible head.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
    /// `eq` plus optional colour temperature, tint and tonal grading.
    Eq {
        /// Brightness as an ffmpeg `eq` fraction: −1..1, neutral 0.
        brightness: f64,
        /// Contrast as an ffmpeg `eq` fraction: neutral 1.
        contrast: f64,
        /// Saturation as an ffmpeg `eq` fraction: neutral 1.
        saturation: f64,
        /// White balance in Kelvin: 1000..=40000, neutral 6500.
        #[serde(default = "default_eq_temperature")]
        temperature: f64,
        /// Green↔magenta balance: −1..=1 (positive = magenta), neutral 0.
        #[serde(default)]
        tint: f64,
        /// Highlight tonal recovery/boost: −1..=1, neutral 0.
        #[serde(default)]
        highlights: f64,
        /// Shadow tonal lift/crush: −1..=1, neutral 0.
        #[serde(default)]
        shadows: f64,
        /// Keyframes at authored clip-relative timeline seconds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<EqKey>,
        /// Authored-line origin relative to the clip's visible head.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
    /// `lut3d=file=…`.
    Lut {
        /// Path to the 3D LUT file.
        path: String,
        /// Keyframes at authored clip-relative timeline seconds.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<LutKey>,
        /// Authored-line origin relative to the clip's visible head.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
}

impl Effect {
    /// A static crop effect (no keys, zero origin).
    pub fn crop(x: f64, y: f64, w: f64, h: f64) -> Self {
        Effect::Crop {
            x,
            y,
            w,
            h,
            keys: Vec::new(),
            origin: zero_seconds(),
        }
    }

    /// A static scale effect (no keys, zero origin).
    pub fn scale(w: f64, h: f64) -> Self {
        Effect::Scale {
            w,
            h,
            keys: Vec::new(),
            origin: zero_seconds(),
        }
    }

    /// A static offset effect (no keys, zero origin).
    pub fn offset(x: f64, y: f64) -> Self {
        Effect::Offset {
            x,
            y,
            keys: Vec::new(),
            origin: zero_seconds(),
        }
    }

    /// A static `eq` effect with neutral colour controls (no keys, zero origin).
    pub fn eq(brightness: f64, contrast: f64, saturation: f64) -> Self {
        Effect::Eq {
            brightness,
            contrast,
            saturation,
            temperature: EQ_TEMPERATURE_NEUTRAL,
            tint: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            keys: Vec::new(),
            origin: zero_seconds(),
        }
    }

    /// A static LUT effect (no keys, zero origin).
    pub fn lut(path: String) -> Self {
        Effect::Lut {
            path,
            keys: Vec::new(),
            origin: zero_seconds(),
        }
    }

    /// The short name used by notices, `nile show`, and the effects panel.
    pub fn kind(&self) -> &'static str {
        match self {
            Effect::Crop { .. } => "crop",
            Effect::Scale { .. } => "scale",
            Effect::Offset { .. } => "offset",
            Effect::Eq { .. } => "eq",
            Effect::Lut { .. } => "lut",
        }
    }

    /// Does this effect carry crop keyframes?
    pub fn is_keyed_crop(&self) -> bool {
        matches!(
            self,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    }

    /// Does this effect carry keyframes of its own kind?
    pub fn is_keyed(&self) -> bool {
        self.key_count() > 0
    }

    /// How many keyframes this effect holds (0 for a static effect).
    pub fn key_count(&self) -> usize {
        match self {
            Effect::Crop { keys, .. } => keys.len(),
            Effect::Scale { keys, .. } => keys.len(),
            Effect::Offset { keys, .. } => keys.len(),
            Effect::Eq { keys, .. } => keys.len(),
            Effect::Lut { keys, .. } => keys.len(),
        }
    }

    /// The effect's authored-line origin relative to the clip's visible head.
    pub fn origin(&self) -> Seconds {
        match self {
            Effect::Crop { origin, .. }
            | Effect::Scale { origin, .. }
            | Effect::Offset { origin, .. }
            | Effect::Eq { origin, .. }
            | Effect::Lut { origin, .. } => *origin,
        }
    }

    /// Can this effect's authored line be evaluated over `duration` without
    /// overflowing the exact-rational grid? False for a hostile origin/duration
    /// sum or adjacent key span; the exporter refuses those as a typed span
    /// error instead of silently falling back to the base.
    pub fn key_times_representable(&self, duration: Seconds) -> bool {
        let keys_ok = |origin: Seconds| crate::time::checked_add(&origin, &duration).is_some();
        let spans_ok = |times: &[Seconds]| {
            times
                .windows(2)
                .all(|pair| crate::time::checked_sub(&pair[1], &pair[0]).is_some())
        };
        match self {
            Effect::Crop { keys, origin, .. } => {
                keys_ok(*origin) && spans_ok(&keys.iter().map(|k| k.at).collect::<Vec<_>>())
            }
            Effect::Scale { keys, origin, .. } => {
                keys_ok(*origin) && spans_ok(&keys.iter().map(|k| k.at).collect::<Vec<_>>())
            }
            Effect::Offset { keys, origin, .. } => {
                keys_ok(*origin) && spans_ok(&keys.iter().map(|k| k.at).collect::<Vec<_>>())
            }
            Effect::Eq { keys, origin, .. } => {
                keys_ok(*origin) && spans_ok(&keys.iter().map(|k| k.at).collect::<Vec<_>>())
            }
            Effect::Lut { keys, origin, .. } => {
                keys_ok(*origin) && spans_ok(&keys.iter().map(|k| k.at).collect::<Vec<_>>())
            }
        }
    }

    /// Resolve this effect's parameters at clip-local `local` seconds,
    /// honoring its authored `origin`. Before the authored head (or with no
    /// keys) the static fields hold; between keys the previous snapshot (or
    /// base) ramps to the destination key with that key's ease; after the
    /// last key its snapshot holds. `lut` is discrete: the latest key at or
    /// before the sample supplies the path.
    pub fn at(&self, local: Seconds) -> ResolvedEffect {
        match self {
            Effect::Crop {
                x,
                y,
                w,
                h,
                keys,
                origin,
            } => ResolvedEffect::Crop(sample_keyed(
                &CropWindow {
                    x: *x,
                    y: *y,
                    w: *w,
                    h: *h,
                },
                keys,
                *origin,
                local,
                |p| [p.x, p.y, p.w, p.h],
                |[x, y, w, h]| CropWindow { x, y, w, h },
            )),
            Effect::Scale { w, h, keys, origin } => ResolvedEffect::Scale(sample_keyed(
                &ScaleParams { w: *w, h: *h },
                keys,
                *origin,
                local,
                |p| [p.w, p.h],
                |[w, h]| ScaleParams { w, h },
            )),
            Effect::Offset { x, y, keys, origin } => ResolvedEffect::Offset(sample_keyed(
                &OffsetParams { x: *x, y: *y },
                keys,
                *origin,
                local,
                |p| [p.x, p.y],
                |[x, y]| OffsetParams { x, y },
            )),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                keys,
                origin,
            } => ResolvedEffect::Eq(sample_keyed(
                &EqParams {
                    brightness: *brightness,
                    contrast: *contrast,
                    saturation: *saturation,
                    temperature: *temperature,
                    tint: *tint,
                    highlights: *highlights,
                    shadows: *shadows,
                },
                keys,
                *origin,
                local,
                |p| {
                    [
                        p.brightness,
                        p.contrast,
                        p.saturation,
                        p.temperature,
                        p.tint,
                        p.highlights,
                        p.shadows,
                    ]
                },
                |[
                    brightness,
                    contrast,
                    saturation,
                    temperature,
                    tint,
                    highlights,
                    shadows,
                ]| EqParams {
                    brightness,
                    contrast,
                    saturation,
                    temperature,
                    tint,
                    highlights,
                    shadows,
                },
            )),
            Effect::Lut { path, keys, origin } => ResolvedEffect::Lut(LutParams {
                path: sample_discrete_path(path, keys, *origin, local),
            }),
        }
    }

    /// Resolve every effect in `effects` at clip-local `local` seconds, in
    /// stack order — the one pure entry point the renderer and checks use.
    pub fn resolved_stack(effects: &[Effect], local: Seconds) -> Vec<ResolvedEffect> {
        effects.iter().map(|effect| effect.at(local)).collect()
    }

    /// Why this effect cannot be persisted, or `None` when it is valid.
    ///
    /// Refuses non-finite parameters and values outside the model's bounds:
    /// a crop window/key/origin, scale percentages, offset travel, and the
    /// `eq` fractions. Every key is validated by its own kind, with
    /// strictly increasing non-negative times and a bounded origin.
    pub fn validation_error(&self) -> Option<&'static str> {
        if !self.is_finite() {
            return Some("effect parameter is non-finite");
        }
        match self {
            Effect::Crop {
                x,
                y,
                w,
                h,
                keys,
                origin,
            } => {
                let bad = |x: f64, y: f64, w: f64, h: f64| {
                    x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 || x + w > 100.0 || y + h > 100.0
                };
                if bad(*x, *y, *w, *h)
                    || keys
                        .iter()
                        .any(|key| bad(key.params.x, key.params.y, key.params.w, key.params.h))
                    || key_times_bad(keys, *origin)
                {
                    Some("effect parameter is out of range")
                } else {
                    None
                }
            }
            Effect::Scale { w, h, keys, origin } => {
                let ok =
                    |w: f64, h: f64| (1.0..=1000.0).contains(&w) && (1.0..=1000.0).contains(&h);
                if !ok(*w, *h)
                    || keys.iter().any(|key| !ok(key.params.w, key.params.h))
                    || key_times_bad(keys, *origin)
                {
                    Some("scale width/height must be 1..=1000")
                } else {
                    None
                }
            }
            Effect::Offset { x, y, keys, origin } => {
                let ok =
                    |x: f64, y: f64| (-100.0..=100.0).contains(&x) && (-100.0..=100.0).contains(&y);
                if !ok(*x, *y)
                    || keys.iter().any(|key| !ok(key.params.x, key.params.y))
                    || key_times_bad(keys, *origin)
                {
                    Some("offset x/y must be -100..=100")
                } else {
                    None
                }
            }
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                keys,
                origin,
            } => {
                let base = EqParams {
                    brightness: *brightness,
                    contrast: *contrast,
                    saturation: *saturation,
                    temperature: *temperature,
                    tint: *tint,
                    highlights: *highlights,
                    shadows: *shadows,
                }
                .validation_error();
                if base.is_some() {
                    base
                } else if let Some(why) = keys.iter().find_map(|key| key.params.validation_error())
                {
                    Some(why)
                } else if key_times_bad(keys, *origin) {
                    Some("effect parameter is out of range")
                } else {
                    None
                }
            }
            Effect::Lut { path, keys, origin } => {
                if path.trim().is_empty()
                    || keys.iter().any(|key| key.params.path.trim().is_empty())
                {
                    Some("lut path must not be empty")
                } else if key_times_bad(keys, *origin) {
                    Some("effect parameter is out of range")
                } else {
                    None
                }
            }
        }
    }

    /// Whether [`Effect::validation_error`] reports no problem: every numeric
    /// parameter is finite and inside its model bounds.
    pub fn is_valid(&self) -> bool {
        self.validation_error().is_none()
    }

    /// Every numeric parameter is finite (base fields and every key's params).
    pub fn is_finite(&self) -> bool {
        match self {
            Effect::Crop {
                x, y, w, h, keys, ..
            } => {
                [x, y, w, h].iter().all(|v| v.is_finite())
                    && keys.iter().all(|key| {
                        [key.params.x, key.params.y, key.params.w, key.params.h]
                            .iter()
                            .all(|v| v.is_finite())
                    })
            }
            Effect::Scale { w, h, keys, .. } => {
                w.is_finite()
                    && h.is_finite()
                    && keys
                        .iter()
                        .all(|key| key.params.w.is_finite() && key.params.h.is_finite())
            }
            Effect::Offset { x, y, keys, .. } => {
                x.is_finite()
                    && y.is_finite()
                    && keys
                        .iter()
                        .all(|key| key.params.x.is_finite() && key.params.y.is_finite())
            }
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                keys,
                ..
            } => {
                [
                    brightness,
                    contrast,
                    saturation,
                    temperature,
                    tint,
                    highlights,
                    shadows,
                ]
                .iter()
                .all(|v| v.is_finite())
                    && keys.iter().all(|key| {
                        [
                            &key.params.brightness,
                            &key.params.contrast,
                            &key.params.saturation,
                            &key.params.temperature,
                            &key.params.tint,
                            &key.params.highlights,
                            &key.params.shadows,
                        ]
                        .iter()
                        .all(|v| v.is_finite())
                    })
            }
            Effect::Lut { .. } => true,
        }
    }

    /// The parameters as one line — the panel's detail column.
    pub fn details(&self) -> String {
        let base = match self {
            Effect::Crop { x, y, w, h, .. } => format!("{w}×{h} @ {x},{y}"),
            Effect::Scale { w, h, .. } => format!("{w}% × {h}%"),
            Effect::Offset { x, y, .. } => format!("x {x}% · y {y}%"),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                ..
            } => {
                let mut out = format!("b {brightness} · c {contrast} · s {saturation}");
                if *temperature != EQ_TEMPERATURE_NEUTRAL {
                    out.push_str(&format!(" · temp {temperature} K"));
                }
                if *tint != 0.0 {
                    out.push_str(&format!(" · tint {tint}"));
                }
                if *highlights != 0.0 {
                    out.push_str(&format!(" · hi {highlights}"));
                }
                if *shadows != 0.0 {
                    out.push_str(&format!(" · sh {shadows}"));
                }
                out
            }
            // The full path is noise in a one-line row; the file name is the
            // part that identifies the LUT.
            Effect::Lut { path, .. } => std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
        };
        let keys = self.key_count();
        if keys == 0 {
            base
        } else {
            format!("{base} · {keys} key(s)")
        }
    }

    /// The ffmpeg filters for a whole chain, comma-joined (empty when nothing
    /// renders). The picture box is threaded through: `scale` resizes the
    /// current box about its centre, `crop` selects a window inside it, and colour
    /// effects leave it alone. Anything outside the box is transparent, so a
    /// lower track shows through (black when none does — the classic
    /// single-track graph drops alpha at the end).
    pub fn chain(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, false)
    }

    /// Like [`Effect::chain`], but marks every `crop` filter `exact=1` so an
    /// odd-sized window renders at the pixel size `Effect::geometry` tracks
    /// (ffmpeg otherwise floors odd crop sizes to the chroma subsampling).
    /// Used by the keyed stack passes; the static chain stays byte-identical.
    pub fn chain_exact(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, true)
    }

    /// The picture geometry a whole chain leaves on `canvas`: the visible box
    /// and the projection from the source frame's normalized `[0, 1]`
    /// coordinates. This is the same tracker [`Effect::chain`] builds its
    /// filters from, so a check can never drift from the rendered picture.
    ///
    /// Static-chain view: callers that see keyframes resolve [`Effect::at`]
    /// (or [`Effect::resolved_stack`]) at the sampled time first.
    pub fn geometry(effects: &[Effect], canvas: (u32, u32)) -> EffectGeometry {
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture, false).1;
        }
        EffectGeometry { picture }
    }

    /// The geometry tracker for a chain compiled on a `scale`× supersampled
    /// source canvas (keyed deliverables use 2×). Use the geometry's
    /// `*_scaled` accessors to read boxes/projections back in source pixels.
    pub(crate) fn geometry_scaled(
        effects: &[Effect],
        canvas: (u32, u32),
        scale: u32,
    ) -> EffectGeometry {
        let scale = scale.max(1);
        if scale == 1 {
            return Self::geometry(effects, canvas);
        }
        let scaled = (
            canvas.0.saturating_mul(scale),
            canvas.1.saturating_mul(scale),
        );
        let mut picture = Picture::full(scaled);
        for effect in effects {
            picture = effect.apply(scaled, picture, false).1;
        }
        EffectGeometry { picture }
    }

    /// Does the chain leave any transparent canvas? The monitor composites the
    /// layer below when it does; the export's overlay handles it directly.
    pub fn masks(effects: &[Effect], canvas: (u32, u32)) -> bool {
        // A keyed geometry effect may mask the canvas at some key even when
        // its static base is full-frame; composite conservatively then.
        if effects.iter().any(|effect| {
            effect.is_keyed()
                && matches!(
                    effect,
                    Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
                )
        }) {
            return true;
        }
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture, false).1;
        }
        !picture.content.is_full(canvas)
    }

    /// Shift a keyed effect's authored origin when `removed` timeline seconds
    /// disappear from the clip's head (negative grows it). Static effects
    /// stay static: their origin stays zero.
    pub(crate) fn shift_origin_if_keyed(&mut self, removed: Seconds) {
        match self {
            Effect::Crop { keys, origin, .. } if !keys.is_empty() => *origin += removed,
            Effect::Scale { keys, origin, .. } if !keys.is_empty() => *origin += removed,
            Effect::Offset { keys, origin, .. } if !keys.is_empty() => *origin += removed,
            Effect::Eq { keys, origin, .. } if !keys.is_empty() => *origin += removed,
            Effect::Lut { keys, origin, .. } if !keys.is_empty() => *origin += removed,
            _ => {}
        }
    }

    /// Retime every keyed effect onto the same source frames.
    pub(crate) fn retime_keys(
        &mut self,
        old_in: Seconds,
        old_speed: Seconds,
        new_in: Seconds,
        new_speed: Seconds,
    ) {
        match self {
            Effect::Crop { keys, origin, .. } => {
                retime_list(keys, origin, old_in, old_speed, new_in, new_speed)
            }
            Effect::Scale { keys, origin, .. } => {
                retime_list(keys, origin, old_in, old_speed, new_in, new_speed)
            }
            Effect::Offset { keys, origin, .. } => {
                retime_list(keys, origin, old_in, old_speed, new_in, new_speed)
            }
            Effect::Eq { keys, origin, .. } => {
                retime_list(keys, origin, old_in, old_speed, new_in, new_speed)
            }
            Effect::Lut { keys, origin, .. } => {
                retime_list(keys, origin, old_in, old_speed, new_in, new_speed)
            }
        }
    }

    /// Scale every keyed effect's key offsets and origin by a duration ratio.
    pub(crate) fn scale_keys(&mut self, ratio: Seconds) {
        if ratio <= Seconds::from_integer(0) {
            return;
        }
        match self {
            Effect::Crop { keys, origin, .. } => scale_list(keys, origin, ratio),
            Effect::Scale { keys, origin, .. } => scale_list(keys, origin, ratio),
            Effect::Offset { keys, origin, .. } => scale_list(keys, origin, ratio),
            Effect::Eq { keys, origin, .. } => scale_list(keys, origin, ratio),
            Effect::Lut { keys, origin, .. } => scale_list(keys, origin, ratio),
        }
    }

    /// One effect: its filter and the picture box it leaves behind. Computing
    /// both together keeps the emitted geometry and the tracked box from
    /// drifting apart.
    fn apply(&self, canvas: (u32, u32), picture: Picture, exact: bool) -> (String, Picture) {
        match self {
            Effect::Crop { x, y, w, h, .. } => {
                if picture.content.is_empty() {
                    return (String::new(), picture); // already invisible
                }
                let next = crop_content(*x, *y, *w, *h, picture.content);
                if next == picture.content {
                    return (String::new(), picture); // no inset: nothing to mask
                }
                let (fw, fh) = canvas;
                let (x, y) = (next.x, next.y);
                (
                    format!(
                        "format=yuva420p,crop={}:{}:{x}:{y}{exact},\
                         pad={fw}:{fh}:{x}:{y}:color=black@0",
                        next.w,
                        next.h,
                        exact = if exact { ":exact=1" } else { "" },
                    ),
                    Picture {
                        content: next,
                        changed: true,
                        ..picture
                    },
                )
            }
            Effect::Scale { w, h, .. } => {
                if picture.content.is_empty() {
                    (String::new(), picture) // already invisible
                } else {
                    scale_content(*w, *h, canvas, picture, exact)
                }
            }
            Effect::Offset { x, y, .. } => offset_content(*x, *y, canvas, picture, exact),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                ..
            } => {
                let mut filters: Vec<String> = Vec::new();
                if *temperature != EQ_TEMPERATURE_NEUTRAL {
                    filters.push(format!("colortemperature=temperature={temperature}"));
                }
                filters.push(format!(
                    "eq=brightness={brightness}:contrast={contrast}:saturation={saturation}"
                ));
                if *tint != 0.0 {
                    let green = -*tint;
                    filters.push(format!(
                        "colorbalance=gs={green}:gm={green}:gh={green}:pl=1"
                    ));
                }
                if *highlights != 0.0 || *shadows != 0.0 {
                    filters.push(format!(
                        "colorbalance=rs={shadows}:gs={shadows}:bs={shadows}:\
                         rh={highlights}:gh={highlights}:bh={highlights}"
                    ));
                }
                (filters.join(","), picture)
            }
            // The path crosses two parsers, so it takes two escapes in this
            // order: the option parser reads `\` as an escape (so `\`, `:` and
            // `'` each need one), then the graph parser needs the whole value
            // quoted, where a literal `'` is `'\''`. Escaping the graph level
            // first would let it eat the option-level backslashes.
            Effect::Lut { path, .. } => {
                let mut option = String::with_capacity(path.len() + 4);
                for ch in path.chars() {
                    if matches!(ch, '\\' | ':' | '\'') {
                        option.push('\\');
                    }
                    option.push(ch);
                }
                let quoted = option.replace('\'', r"'\''");
                (format!("lut3d=file='{quoted}'"), picture)
            }
        }
    }
}

/// Shared chain builder: `exact` adds `:exact=1` to every crop filter.
fn chain_impl(effects: &[Effect], canvas: (u32, u32), exact: bool) -> String {
    let mut picture = Picture::full(canvas);
    let mut parts: Vec<String> = Vec::new();
    for effect in effects {
        let (filter, next) = effect.apply(canvas, picture, exact);
        if !filter.is_empty() {
            parts.push(filter);
        }
        picture = next;
    }
    parts.join(",")
}

/// Are the key times valid: non-negative, strictly increasing, and an origin
/// inside the representable timeline bound?
fn key_times_bad<P>(keys: &[Keyframe<P>], origin: Seconds) -> bool {
    let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
    let zero = Seconds::from_integer(0);
    origin < -limit
        || origin > limit
        || keys.iter().any(|key| key.at < zero)
        || keys.windows(2).any(|pair| pair[0].at >= pair[1].at)
}

/// Sample one keyed effect's numeric parameters at clip-local `local`:
/// `coords`/`build` map the typed parameter snapshot to a fixed coordinate
/// array. Before the authored head (and with no keys) the base holds; an
/// exact key returns its own snapshot; between keys the previous snapshot (or
/// base) ramps to the destination key with that key's ease; after the last
/// key its snapshot holds.
fn sample_keyed<P, const N: usize>(
    base: &P,
    keys: &[Keyframe<P>],
    origin: Seconds,
    local: Seconds,
    coords: impl Fn(&P) -> [f64; N],
    build: impl Fn([f64; N]) -> P,
) -> P {
    if keys.is_empty() {
        return build(coords(base));
    }
    let zero = Seconds::from_integer(0);
    let Some(authored) = crate::time::checked_add(&local, &origin) else {
        return build(coords(base));
    };
    let Some(index) = keys.iter().position(|key| key.at >= authored) else {
        return build(coords(&keys.last().expect("non-empty").params));
    };
    if keys[index].at == authored {
        return build(coords(&keys[index].params));
    }
    if authored <= zero {
        return build(coords(base));
    }
    let (from, to, start, end, ease) = if index == 0 {
        (
            coords(base),
            coords(&keys[0].params),
            zero,
            keys[0].at,
            keys[0].ease,
        )
    } else {
        let prev = &keys[index - 1];
        let cur = &keys[index];
        (
            coords(&prev.params),
            coords(&cur.params),
            prev.at,
            cur.at,
            cur.ease,
        )
    };
    let fraction = linear_fraction(start, end, authored);
    let mut out = [0.0; N];
    for (slot, (a, b)) in out.iter_mut().zip(from.into_iter().zip(to)) {
        *slot = interpolate_eased(a, b, fraction, ease);
    }
    build(out)
}

/// Discrete LUT path at clip-local `local`: the latest key at or before the
/// authored time, else the static base path.
fn sample_discrete_path(
    base: &str,
    keys: &[Keyframe<LutParams>],
    origin: Seconds,
    local: Seconds,
) -> String {
    let Some(authored) = crate::time::checked_add(&local, &origin) else {
        return base.to_string();
    };
    let mut path = base;
    for key in keys {
        if key.at <= authored {
            path = &key.params.path;
        }
    }
    path.to_string()
}

/// Retime one key list and its origin onto the same source frames.
///
/// A key's visible local time is `key.at - origin`, so a moved `asset_in`
/// shifts that visible time through the source boundary: map each key's
/// visible source frame first, then re-add the newly mapped origin. Mapping
/// `key.at` and `origin` independently would cancel the head shift out of
/// `key.at - origin`.
fn retime_list<P>(
    keys: &mut [Keyframe<P>],
    origin: &mut Seconds,
    old_in: Seconds,
    old_speed: Seconds,
    new_in: Seconds,
    new_speed: Seconds,
) {
    if keys.is_empty() {
        return;
    }
    let old_origin = *origin;
    let origin_source = super::model::source_time(old_in, old_speed, old_origin);
    let new_origin = super::model::offset_of_source(new_in, new_speed, origin_source);
    *origin = new_origin;
    for key in keys.iter_mut() {
        let visible = key.at - old_origin;
        let source = super::model::source_time(old_in, old_speed, visible);
        key.at = super::model::offset_of_source(new_in, new_speed, source) + new_origin;
    }
}

/// Scale one key list's offsets and origin by a duration ratio.
fn scale_list<P>(keys: &mut [Keyframe<P>], origin: &mut Seconds, ratio: Seconds) {
    if keys.is_empty() {
        return;
    }
    for key in keys.iter_mut() {
        key.at *= ratio;
    }
    *origin *= ratio;
}
