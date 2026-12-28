//! Image-matte discrete path/channel/invert resolution and validation, kept
//! out of the main effect model so the model module stays within its line
//! budget.

use super::super::keyframe::{ImageMatteChannel, ImageMatteKey, ImageMatteParams, ResolvedEffect};
use crate::time::Seconds;

/// Resolve the latest image-matte key at or before `local` (discrete hold of
/// path, channel and invert), else the static base values.
pub(super) fn resolve_image_matte_effect(effect: &super::Effect, local: Seconds) -> ResolvedEffect {
    let super::Effect::ImageMatte {
        path,
        channel,
        invert,
        keys,
        origin,
    } = effect
    else {
        unreachable!("resolve_image_matte_effect called for another effect kind");
    };
    resolve_image_matte(path, *channel, *invert, keys, *origin, local)
}

fn resolve_image_matte(
    base: &str,
    channel: ImageMatteChannel,
    invert: bool,
    keys: &[ImageMatteKey],
    origin: Seconds,
    local: Seconds,
) -> ResolvedEffect {
    let Some(authored) = crate::time::checked_add(&local, &origin) else {
        return ResolvedEffect::ImageMatte(ImageMatteParams {
            path: base.to_string(),
            channel,
            invert,
        });
    };
    let mut path = base;
    let mut out_channel = channel;
    let mut out_invert = invert;
    for key in keys {
        if key.at <= authored {
            path = &key.params.path;
            out_channel = key.params.channel;
            out_invert = key.params.invert;
        }
    }
    ResolvedEffect::ImageMatte(ImageMatteParams {
        path: path.to_string(),
        channel: out_channel,
        invert: out_invert,
    })
}

/// Validate an image matte base and every key path.
pub(super) fn validate_image_matte(
    base: &str,
    keys: &[ImageMatteKey],
    origin: Seconds,
) -> Option<&'static str> {
    if base.trim().is_empty() || keys.iter().any(|key| key.params.path.trim().is_empty()) {
        Some("image matte path must not be empty")
    } else if super::key_times_bad(keys, origin) {
        Some("effect parameter is out of range")
    } else {
        None
    }
}
