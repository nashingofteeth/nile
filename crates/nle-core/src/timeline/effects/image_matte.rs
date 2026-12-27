//! Image-matte discrete path resolution and validation, kept out of the main
//! effect model so the model module stays within its line budget.

use super::super::keyframe::{ImageMatteKey, ImageMatteParams, ResolvedEffect};
use crate::time::Seconds;

/// Resolve the latest image-matte key at or before `local` (discrete hold),
/// else the static base path.
pub(super) fn resolve_image_matte(
    base: &str,
    keys: &[ImageMatteKey],
    origin: Seconds,
    local: Seconds,
) -> ResolvedEffect {
    let Some(authored) = crate::time::checked_add(&local, &origin) else {
        return ResolvedEffect::ImageMatte(ImageMatteParams {
            path: base.to_string(),
        });
    };
    let mut path = base;
    for key in keys {
        if key.at <= authored {
            path = &key.params.path;
        }
    }
    ResolvedEffect::ImageMatte(ImageMatteParams {
        path: path.to_string(),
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
