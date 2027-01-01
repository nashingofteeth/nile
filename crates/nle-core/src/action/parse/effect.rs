//! The `effect` verb: build an [`Effect`] from flags (or a keyframe for any
//! effect kind when `--at` names one).

use crate::time::Seconds;
use crate::timeline::{
    EQ_TEMPERATURE_NEUTRAL, Ease, Effect, ImageMatteChannel, MATTE_FEATHER_DEFAULT,
};

use super::super::{Action, EffectKeyParams};
use super::values::{
    default_segment_id, opt_f64, opt_segment_id, opt_time, opt_usize, parse_track,
};
use super::{Flags, ParseDefaults, ParseError};

/// The `:effect` / `nile effect` usage string — one spelling for both
/// front-ends.
pub const EFFECT_USAGE: &str = ":effect [--clip N] [--track N] [--index N] \
     [--at T] [--ease linear|smoothstep] \
     crop --x P --y P --w P --h P (% window: x/y top-left, w/h size) | \
     scale --w P --h P (%: 100 = unchanged) | \
     offset --x P --y P (% of the way to the edge; ±100 = off-screen) | \
     matte --x P --y P --w P --h P --feather P (% ellipse window; soft alpha edge) | \
     image-matte --path P [--channel luma|alpha] [--invert] (mask image; white keeps, black hides unless inverted) | \
     eq [--brightness --contrast --saturation --temperature --tint --highlights --shadows] | lut --path P | \
     rm [--index N] | clear (one per kind: adding a kind again replaces it; \
     --index N replaces that row instead of appending; --at T adds/replaces \
     a key of that kind with the same parameters)";

/// Parse a keyframe ease name. `smooth` is a convenience alias for
/// `smoothstep`; the model stores the typed [`Ease`], never the word.
pub fn parse_ease(name: &str) -> Result<Ease, ParseError> {
    match name {
        "linear" => Ok(Ease::Linear),
        "smoothstep" | "smooth" => Ok(Ease::Smoothstep),
        other => Err(ParseError::Invalid(format!(
            "--ease expects linear or smoothstep, got {other:?}"
        ))),
    }
}

/// The parameters of an effect call, before the kind picks which of them
/// apply. Built by the shared `:cmd` parser (the CLI routes catalog verbs here
/// after clap parses only its surface) and by the TUI effect forms; all call
/// [`effect_from_args`], so a new kind can't drift between them.
#[derive(Debug, Clone, Default)]
pub struct EffectArgs {
    /// crop/scale: width/height as percentages of the source (crop window
    /// size; scale 100 = unchanged).
    pub w: Option<f64>,
    /// crop/scale: height as a percentage of the source.
    pub h: Option<f64>,
    /// crop/offset: x/y as percentages of the picture at that point (crop
    /// top-left; offset 0 = no move).
    pub x: Option<f64>,
    /// crop/offset: y as a percentage of the picture.
    pub y: Option<f64>,
    /// `eq` brightness as an ffmpeg fraction: −1..1, neutral 0.
    pub brightness: Option<f64>,
    /// `eq` contrast as an ffmpeg fraction: neutral 1.
    pub contrast: Option<f64>,
    /// `eq` saturation as an ffmpeg fraction: neutral 1.
    pub saturation: Option<f64>,
    /// `eq` temperature in Kelvin: 1000..=40000, neutral 6500.
    pub temperature: Option<f64>,
    /// `eq` green↔magenta balance: −1..=1, neutral 0.
    pub tint: Option<f64>,
    /// `eq` highlight tonal recovery/boost: −1..=1, neutral 0.
    pub highlights: Option<f64>,
    /// `eq` shadow tonal lift/crush: −1..=1, neutral 0.
    pub shadows: Option<f64>,
    /// `lut` file path.
    pub path: Option<String>,
    /// `matte` soft edge width, as a percentage of the ellipse radius.
    pub feather: Option<f64>,
    /// `image-matte` mask channel: luma (default) or alpha.
    pub channel: Option<String>,
    /// `image-matte` invert the mask polarity (bare `--invert`).
    pub invert: Option<bool>,
}

/// The effect parameters that were set on this call, by long flag name.
fn effect_flags_set(a: &EffectArgs) -> Vec<&'static str> {
    let mut set = Vec::new();
    if a.w.is_some() {
        set.push("w");
    }
    if a.h.is_some() {
        set.push("h");
    }
    if a.x.is_some() {
        set.push("x");
    }
    if a.y.is_some() {
        set.push("y");
    }
    if a.brightness.is_some() {
        set.push("brightness");
    }
    if a.contrast.is_some() {
        set.push("contrast");
    }
    if a.saturation.is_some() {
        set.push("saturation");
    }
    if a.temperature.is_some() {
        set.push("temperature");
    }
    if a.tint.is_some() {
        set.push("tint");
    }
    if a.highlights.is_some() {
        set.push("highlights");
    }
    if a.shadows.is_some() {
        set.push("shadows");
    }
    if a.path.is_some() {
        set.push("path");
    }
    if a.feather.is_some() {
        set.push("feather");
    }
    if a.channel.is_some() {
        set.push("channel");
    }
    if a.invert.is_some() {
        set.push("invert");
    }
    set
}

/// Build a typed [`Effect`] from `kind` and its parameters. The one place the
/// defaults, accepted ranges and per-kind flag ownership live.
pub fn effect_from_args(kind: &str, a: EffectArgs) -> Result<Effect, ParseError> {
    // A parameter belonging to another effect kind is a typo, not a silent
    // no-op: name it the way `expect_from_args` refuses foreign check flags.
    let owned: &[&str] = match kind {
        "crop" => &["x", "y", "w", "h"],
        "scale" => &["w", "h"],
        "offset" => &["x", "y"],
        "matte" => &["x", "y", "w", "h", "feather"],
        "image-matte" => &["path", "channel", "invert"],
        "eq" => &[
            "brightness",
            "contrast",
            "saturation",
            "temperature",
            "tint",
            "highlights",
            "shadows",
        ],
        "lut" => &["path"],
        _ => return Err(ParseError::Invalid(EFFECT_USAGE.to_string())),
    };
    for flag in effect_flags_set(&a) {
        if !owned.contains(&flag) {
            return Err(ParseError::Invalid(format!(
                "effect {kind} does not use --{flag}"
            )));
        }
    }
    let pct = |v: Option<f64>, n: &str, default: f64, min: f64, max: f64| {
        let v = v.unwrap_or(default);
        if !(min..=max).contains(&v) {
            return Err(ParseError::Invalid(format!("{n} must be {min}–{max} (%)")));
        }
        Ok(v)
    };
    match kind {
        "crop" => {
            let x = pct(a.x, "crop x", 0.0, 0.0, 100.0)?;
            let y = pct(a.y, "crop y", 0.0, 0.0, 100.0)?;
            if 100.0 - x < 1.0 {
                return Err(ParseError::Invalid(
                    "crop x leaves less than 1% width".to_string(),
                ));
            }
            if 100.0 - y < 1.0 {
                return Err(ParseError::Invalid(
                    "crop y leaves less than 1% height".to_string(),
                ));
            }
            let w = pct(a.w, "crop width", 100.0 - x, 1.0, 100.0)?;
            let h = pct(a.h, "crop height", 100.0 - y, 1.0, 100.0)?;
            if x + w > 100.0 {
                return Err(ParseError::Invalid(
                    "crop x + width must be at most 100%".to_string(),
                ));
            }
            if y + h > 100.0 {
                return Err(ParseError::Invalid(
                    "crop y + height must be at most 100%".to_string(),
                ));
            }
            Ok(Effect::Crop {
                x,
                y,
                w,
                h,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            })
        }
        "scale" => Ok(Effect::scale(
            pct(a.w, "scale width", 100.0, 1.0, 1000.0)?,
            pct(a.h, "scale height", 100.0, 1.0, 1000.0)?,
        )),
        "offset" => Ok(Effect::offset(
            pct(a.x, "offset x", 0.0, -100.0, 100.0)?,
            pct(a.y, "offset y", 0.0, -100.0, 100.0)?,
        )),
        "matte" => matte_from_args(a),
        // ffmpeg's `eq` is neutral at brightness 0 / contrast 1 /
        // saturation 1: 0 contrast and saturation mean flat and grey.
        // The values ride straight into the project JSON, so they must be
        // bounded: a non-finite float serializes as `null` and a project
        // that can no longer load, and anything outside ffmpeg's own
        // accepted ranges would merely fail the render later. Both are
        // refused here, where the CLI and the TUI form meet.
        "eq" => {
            let bounded = |v: Option<f64>, n: &str, default: f64, min: f64, max: f64| {
                let v = v.unwrap_or(default);
                if !v.is_finite() || !(min..=max).contains(&v) {
                    return Err(ParseError::Invalid(format!("{n} must be {min}–{max}")));
                }
                Ok(v)
            };
            Ok(Effect::Eq {
                brightness: bounded(a.brightness, "eq brightness", 0.0, -1.0, 1.0)?,
                contrast: bounded(a.contrast, "eq contrast", 1.0, -1000.0, 1000.0)?,
                saturation: bounded(a.saturation, "eq saturation", 1.0, 0.0, 3.0)?,
                temperature: bounded(
                    a.temperature,
                    "eq temperature",
                    EQ_TEMPERATURE_NEUTRAL,
                    1000.0,
                    40000.0,
                )?,
                tint: bounded(a.tint, "eq tint", 0.0, -1.0, 1.0)?,
                highlights: bounded(a.highlights, "eq highlights", 0.0, -1.0, 1.0)?,
                shadows: bounded(a.shadows, "eq shadows", 0.0, -1.0, 1.0)?,
                keys: Vec::new(),
                origin: Seconds::from_integer(0),
            })
        }
        "image-matte" => image_matte_from_args(a),
        "lut" => Ok(Effect::lut(
            a.path
                .filter(|p| !p.trim().is_empty())
                .ok_or_else(|| ParseError::Invalid("effect needs --path".to_string()))?,
        )),
        _ => Err(ParseError::Invalid(EFFECT_USAGE.to_string())),
    }
}

fn image_matte_from_args(a: EffectArgs) -> Result<Effect, ParseError> {
    let path = a
        .path
        .filter(|p| !p.trim().is_empty())
        .ok_or_else(|| ParseError::Invalid("image-matte needs --path".to_string()))?;
    let channel = match a.channel.as_deref() {
        None | Some("luma") => ImageMatteChannel::Luma,
        Some("alpha") => ImageMatteChannel::Alpha,
        Some(other) => {
            return Err(ParseError::Invalid(format!(
                "image-matte --channel expects luma or alpha, got {other:?}"
            )));
        }
    };
    Ok(Effect::image_matte_with(
        path,
        channel,
        a.invert.unwrap_or(false),
    ))
}

fn matte_from_args(a: EffectArgs) -> Result<Effect, ParseError> {
    let pct = |v: Option<f64>, n: &str, default: f64| -> Result<f64, ParseError> {
        let v = v.unwrap_or(default);
        if !(0.0..=100.0).contains(&v) {
            return Err(ParseError::Invalid(format!("{n} must be 0–100 (%)")));
        }
        Ok(v)
    };
    let x = pct(a.x, "matte x", 0.0)?;
    let y = pct(a.y, "matte y", 0.0)?;
    if 100.0 - x < 1.0 {
        return Err(ParseError::Invalid(
            "matte x leaves less than 1% width".to_string(),
        ));
    }
    if 100.0 - y < 1.0 {
        return Err(ParseError::Invalid(
            "matte y leaves less than 1% height".to_string(),
        ));
    }
    let w = pct(a.w, "matte width", 100.0 - x)?;
    let h = pct(a.h, "matte height", 100.0 - y)?;
    if w < 1.0 || h < 1.0 {
        return Err(ParseError::Invalid(
            "matte width/height must be 1–100 (%)".to_string(),
        ));
    }
    if x + w > 100.0 {
        return Err(ParseError::Invalid(
            "matte x + width must be at most 100%".to_string(),
        ));
    }
    if y + h > 100.0 {
        return Err(ParseError::Invalid(
            "matte y + height must be at most 100%".to_string(),
        ));
    }
    let feather = pct(a.feather, "matte feather", MATTE_FEATHER_DEFAULT)?;
    Ok(Effect::matte(x, y, w, h, feather))
}

/// Parse `:effect …` into an [`Action`].
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let track = parse_track(f, d)?;
    let clip = match opt_segment_id(f, "clip")? {
        Some(id) => Some(id),
        None => default_segment_id(d.clip)?,
    }
    .map(crate::project::SegmentId::get)
    .ok_or_else(|| {
        ParseError::Invalid(
            "effect addresses a clip — pass --clip N (or run it with the playhead on one)"
                .to_string(),
        )
    })?;
    let kind = f
        .positional()
        .ok_or_else(|| ParseError::Invalid(EFFECT_USAGE.to_string()))?;
    match kind.as_str() {
        "rm" => {
            let index = opt_usize(f, "index")?;
            f.finish(":effect rm [--index N] [--clip N] [--track N]")?;
            Ok(Action::RemoveEffect { track, clip, index })
        }
        "clear" => {
            f.finish(":effect clear [--clip N] [--track N]")?;
            Ok(Action::ClearEffects { track, clip })
        }
        _ => {
            let index = opt_usize(f, "index")?;
            let at = opt_time(f, "at")?;
            if at.is_some() && index.is_some() {
                return Err(ParseError::Invalid(
                    "--index does not apply to an --at keyframe — drop --index".to_string(),
                ));
            }
            let ease_name = f.take("ease");
            let ease = match ease_name.as_deref() {
                Some(name) => parse_ease(name)?,
                None => Ease::Linear,
            };
            // These are percentages/unit floats, not times: parse them as
            // plain numbers so `:effect` matches the CLI's `f64` arguments
            // (a timecode or a rational is refused on both).
            let args = EffectArgs {
                w: opt_f64(f, "w")?,
                h: opt_f64(f, "h")?,
                x: opt_f64(f, "x")?,
                y: opt_f64(f, "y")?,
                brightness: opt_f64(f, "brightness")?,
                contrast: opt_f64(f, "contrast")?,
                saturation: opt_f64(f, "saturation")?,
                temperature: opt_f64(f, "temperature")?,
                tint: opt_f64(f, "tint")?,
                highlights: opt_f64(f, "highlights")?,
                shadows: opt_f64(f, "shadows")?,
                path: f.take("path"),
                feather: opt_f64(f, "feather")?,
                channel: f.take("channel"),
                invert: f.take_bool("invert").then_some(true),
            };
            let effect = effect_from_args(&kind, args)?;
            f.finish(EFFECT_USAGE)?;
            if let Some(at) = at {
                return Ok(Action::EffectKey {
                    track,
                    clip,
                    at,
                    params: EffectKeyParams::from_effect(&effect),
                    ease,
                });
            }
            if ease_name.is_some() {
                return Err(ParseError::Invalid(
                    "--ease applies to an effect keyframe — pass --at T".to_string(),
                ));
            }
            Ok(Action::AddEffect {
                track,
                clip,
                effect,
                index,
            })
        }
    }
}
