//! Matte resolution and validation helpers kept out of the main effect
//! model so the model module stays within its line budget.

use super::super::keyframe::{MatteKey, MatteParams, ResolvedEffect};
use super::{key_times_bad, sample_keyed};
use crate::time::Seconds;

/// Resolve a matte window and feather at clip-local `local`.
pub(super) fn resolve_matte(
    base: MatteParams,
    keys: &[MatteKey],
    origin: Seconds,
    local: Seconds,
) -> ResolvedEffect {
    ResolvedEffect::Matte(sample_keyed(
        &base,
        keys,
        origin,
        local,
        |p| [p.x, p.y, p.w, p.h, p.feather],
        |[x, y, w, h, feather]| MatteParams {
            x,
            y,
            w,
            h,
            feather,
        },
    ))
}

/// Validate a matte base and every key, including key ordering and origin.
pub(super) fn validate_matte(
    base: MatteParams,
    keys: &[MatteKey],
    origin: Seconds,
) -> Option<&'static str> {
    if let Some(why) = base.validation_error() {
        Some(why)
    } else if let Some(why) = keys.iter().find_map(|key| key.params.validation_error()) {
        Some(why)
    } else if key_times_bad(keys, origin) {
        Some("effect parameter is out of range")
    } else {
        None
    }
}
