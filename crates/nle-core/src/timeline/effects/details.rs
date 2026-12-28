//! One-line effect details for `nile show` and the effects panel, kept out
//! of the effect model so the model file stays within its line budget.

use super::super::keyframe::{EQ_TEMPERATURE_NEUTRAL, ImageMatteChannel};
use super::Effect;

pub(super) fn details(effect: &Effect) -> String {
    let base = match effect {
        Effect::Crop { x, y, w, h, .. } => format!("{w}×{h} @ {x},{y}"),
        Effect::Scale { w, h, .. } => format!("{w}% × {h}%"),
        Effect::Offset { x, y, .. } => format!("x {x}% · y {y}%"),
        Effect::Matte {
            x,
            y,
            w,
            h,
            feather,
            ..
        } => format!("{w}×{h} @ {x},{y} · feather {feather}%"),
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
        // part that identifies the file.
        Effect::ImageMatte {
            path,
            channel,
            invert,
            ..
        } => {
            let name = std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone());
            let mut out = name;
            if *channel == ImageMatteChannel::Alpha {
                out.push_str(" · alpha");
            }
            if *invert {
                out.push_str(" · invert");
            }
            out
        }
        Effect::Lut { path, .. } => std::path::Path::new(path)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.clone()),
    };
    let keys = effect.key_count();
    if keys == 0 {
        base
    } else {
        format!("{base} · {keys} key(s)")
    }
}
