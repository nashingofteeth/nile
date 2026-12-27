//! Key-list retime and duration-scale helpers kept out of the main effect
//! model so the model module stays within its line budget.

use super::super::keyframe::Keyframe;
use crate::time::Seconds;

/// Retime one key list and its origin onto the same source frames.
///
/// A key's visible local time is `key.at - origin`; retiming scales authored
/// coordinates by `old_speed / new_speed` and shifts the origin by the
/// `asset_in` head move `(new_in - old_in) / new_speed`. Mapping `key.at` and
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
) {
    if keys.is_empty() {
        return;
    }
    let least = keys.iter().map(|key| key.at).min().unwrap_or_default();
    let ratio = old_speed / new_speed;
    let delta = (old_in - new_in) / new_speed;
    let shift = -(least * ratio + delta + delta).min(Seconds::from_integer(0));
    for key in keys.iter_mut() {
        key.at = key.at * ratio + delta + delta + shift;
    }
    *origin = *origin * ratio + delta + shift;
}

/// Scale one key list's offsets and origin by a duration ratio.
pub(super) fn scale_list<P>(keys: &mut [Keyframe<P>], origin: &mut Seconds, ratio: Seconds) {
    if keys.is_empty() {
        return;
    }
    for key in keys.iter_mut() {
        key.at *= ratio;
    }
    *origin *= ratio;
}
