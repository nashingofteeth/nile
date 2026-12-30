//! Key-list retime and duration-scale helpers kept out of the main effect
//! model so the model module stays within its line budget.

use super::super::keyframe::Keyframe;
use crate::time::{Seconds, checked_add, checked_div, checked_mul, checked_sub};
use crate::timeline::MAX_TIMELINE_SECONDS;

fn origin_in_bounds(origin: &Seconds) -> bool {
    let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
    *origin >= -limit && *origin <= limit
}

/// Retime one key list and its origin onto the same source frames.
///
/// A key's visible local time is `key.at - origin`; retiming scales authored
/// coordinates by `old_speed / new_speed` and shifts the origin by the
/// `asset_in` head move `(old_in - new_in) / new_speed`. Mapping `key.at` and
/// `origin` independently through the source boundary would cancel that head
/// shift out of `key.at - origin`. Adding the same gauge shift to every key
/// and the origin keeps mapped keys nonnegative without moving their visible
/// times when the head moves later.
pub(super) fn retime_list<P>(
    keys: &mut [Keyframe<P>],
    origin: &mut Seconds,
    old_in: Seconds,
    old_speed: Seconds,
    new_in: Seconds,
    new_speed: Seconds,
) -> Option<()> {
    if keys.is_empty() {
        return Some(());
    }
    let zero = Seconds::from_integer(0);
    let least = keys.iter().map(|key| key.at).min()?;
    let ratio = checked_div(&old_speed, &new_speed)?;
    let delta = checked_div(&checked_sub(&old_in, &new_in)?, &new_speed)?;
    let two_delta = checked_add(&delta, &delta)?;
    let pre_shift = checked_add(&checked_mul(&least, &ratio)?, &two_delta)?;
    let shift = if pre_shift < zero {
        checked_sub(&zero, &pre_shift)?
    } else {
        zero
    };
    let mut next_keys = Vec::with_capacity(keys.len());
    for key in keys.iter() {
        let scaled = checked_mul(&key.at, &ratio)?;
        let shifted = checked_add(&scaled, &two_delta)?;
        next_keys.push(checked_add(&shifted, &shift)?);
    }
    let next_origin = checked_add(&checked_add(&checked_mul(origin, &ratio)?, &delta)?, &shift)?;
    if !origin_in_bounds(&next_origin) {
        return None;
    }
    for (key, at) in keys.iter_mut().zip(next_keys) {
        key.at = at;
    }
    *origin = next_origin;
    Some(())
}

/// Scale one key list's offsets and origin by a duration ratio.
pub(super) fn scale_list<P>(
    keys: &mut [Keyframe<P>],
    origin: &mut Seconds,
    ratio: Seconds,
) -> Option<()> {
    if keys.is_empty() {
        return Some(());
    }
    let mut next_keys = Vec::with_capacity(keys.len());
    for key in keys.iter() {
        next_keys.push(checked_mul(&key.at, &ratio)?);
    }
    let next_origin = checked_mul(origin, &ratio)?;
    if !origin_in_bounds(&next_origin) {
        return None;
    }
    for (key, at) in keys.iter_mut().zip(next_keys) {
        key.at = at;
    }
    *origin = next_origin;
    Some(())
}
