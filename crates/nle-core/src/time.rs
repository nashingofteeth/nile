//! Rational time — exact fractions instead of floating point.
//!
//! A timeline stored as f64 seconds accumulates rounding error: edit a clip
//! thousands of times and the pieces drift apart. Fractions can't drift —
//! 30000/1001 fps stays 30000/1001, exactly, forever.

use num_rational::Rational64;
use thiserror::Error;

/// A span of time in exact seconds (numerator/denominator).
/// 12.5s = 25/2, one frame at 29.97fps = 1001/30000.
pub type Seconds = Rational64;

/// Why a time string could not be parsed.
#[derive(Debug, Error, PartialEq)]
pub enum TimeError {
    /// The input was empty (after trimming).
    #[error("time string is empty")]
    Empty,
    /// The input is not a time; the string is the offending input.
    #[error("invalid time: {0:?}")]
    Invalid(String),
    /// A time had more than three `:`-separated fields.
    #[error("expected at most hh:mm:ss, got too many ':' parts")]
    TooManyParts,
    /// Folding the fields overflowed `i64` (an absurd hour field).
    #[error("time is too large to represent")]
    TooLarge,
}

/// Parse "12", "12.5", "1:02", "0:00:01.250" into exact Seconds.
///
/// Hours/min/sec are folded left-to-right: (((h * 60) + m) * 60) + s.
pub fn parse_time(input: &str) -> Result<Seconds, TimeError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(TimeError::Empty);
    }
    if input.starts_with('-') {
        return Err(TimeError::Invalid(input.to_string()));
    }
    // A bare exact rational (`67531/50`) is a time too: selection/plan
    // payloads use it, and a user copying one into `--at/--out/--dur` should
    // not have to convert it to a decimal first.
    if !input.contains(':')
        && let Some(value) = parse_rate(input)
    {
        return Ok(value);
    }
    let parts: Vec<&str> = input.split(':').collect();
    if parts.len() > 3 {
        return Err(TimeError::TooManyParts);
    }

    let mut total = Seconds::from_integer(0);
    for part in &parts {
        let part = parse_component(part)?;
        // `Ratio`'s `*`/`+` panic on overflow in debug and wrap in release;
        // a user-supplied hour field must be a typed refusal instead.
        total = checked_mul(&total, &Seconds::from_integer(60))
            .and_then(|scaled| checked_add(&scaled, &part))
            .ok_or(TimeError::TooLarge)?;
    }
    Ok(total)
}

/// One ":"-separated component: whole units, optionally with a decimal part.
fn parse_component(part: &str) -> Result<Seconds, TimeError> {
    let invalid = || TimeError::Invalid(part.to_string());
    if part.is_empty() {
        return Err(invalid());
    }
    let (whole, frac) = match part.split_once('.') {
        Some((w, f)) => (w, Some(f)),
        None => (part, None),
    };
    let whole = if whole.is_empty() { "0" } else { whole };
    if !whole.bytes().all(|b| b.is_ascii_digit()) {
        return Err(invalid());
    }
    let units: i64 = whole.parse().map_err(|_| invalid())?;

    match frac {
        None => Ok(Seconds::from_integer(units)),
        // Up to 9 decimal digits: nanosecond granularity, no precision loss.
        Some(f) if !f.is_empty() && f.len() <= 9 && f.bytes().all(|b| b.is_ascii_digit()) => {
            let denom: i64 = 10i64.pow(f.len() as u32);
            let num: i64 = f.parse().map_err(|_| invalid())?;
            units
                .checked_mul(denom)
                .and_then(|u| u.checked_add(num))
                .ok_or_else(invalid)
                .map(|n| Seconds::new(n, denom))
        }
        _ => Err(invalid()),
    }
}

/// Exact seconds → f64 for position math (playhead, boundaries, spans).
/// The float boundary every caller was open-coding as
/// `*t.numer() as f64 / *t.denom() as f64`.
pub fn secs_f64(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}

/// Whole frames in `span` at `fps`, rounded half away from zero, or `None`
/// when that count does not fit `i64` or the grid is finer than `Ratio<i64>`
/// can encode. The i128 product keeps `span * fps` exact instead of letting
/// `Rational64` cross-multiply two `i64`s into an overflow (a debug panic, a
/// silent wrap in release). The clamp paths and importers share this so an
/// imported boundary and its save-time clamp agree.
pub fn whole_frames(span: Seconds, fps: Seconds) -> Option<i64> {
    let num = i128::from(*span.numer()) * i128::from(*fps.numer());
    let den = i128::from(*span.denom()) * i128::from(*fps.denom());
    if den == 0 {
        return None;
    }
    // Half away from zero, like `Rational64::round`.
    let rounded = if num >= 0 {
        (num + den / 2) / den
    } else {
        (num - den / 2) / den
    };
    i64::try_from(rounded).ok()
}

/// Timeline frame index for a position (the grid `snap`/history use).
pub fn frame_of(fps: Option<&Seconds>, t: f64) -> i64 {
    match fps {
        Some(f) => (t * secs_f64(f)).round() as i64,
        None => t.round() as i64,
    }
}

/// A history frame index back to timeline seconds.
pub fn frame_to_secs(fps: Option<&Seconds>, frame: i64) -> f64 {
    match fps {
        Some(f) => frame as f64 / secs_f64(f),
        None => frame as f64,
    }
}

/// A position snapped onto the frame grid, as exact `Seconds` — the grid
/// the model's `index_at`/history use. Without a frame rate the grid is
/// whole seconds.
pub fn grid_time(fps: Option<&Seconds>, t: f64) -> Seconds {
    match fps {
        Some(fps) => {
            let n = (t * secs_f64(fps)).round() as i64;
            // A grid finer than `Ratio<i64>` can encode (e.g. a one-second
            // position at `i64::MAX/86400` fps) has no exact `n/fps`; fall
            // back to the whole second, the same nearest-safe bound
            // `Project::last_frame` uses, instead of panicking in `Ratio`.
            checked_frames_to_seconds(n, *fps)
                .unwrap_or_else(|| Seconds::from_integer(t.round() as i64))
        }
        None => Seconds::from_integer(t.round() as i64),
    }
}

/// Format for display and for ffmpeg arguments (25/2 → "12.5").
/// Math stays rational; we only touch f64 at this boundary. Values that would
/// round to `0` at six decimals use a plain decimal instead — exact for
/// terminating values, up to 12 significant digits otherwise — so a tiny
/// positive span never prints as `0` (which would make `trim`/`setpts` see a
/// zero duration or divisor).
pub fn format_seconds(t: &Seconds) -> String {
    let value = *t.numer() as f64 / *t.denom() as f64;
    let s = format!("{value:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-" {
        return "0".to_string();
    }
    if (s == "0" || s == "-0") && *t != Seconds::from_integer(0) {
        return format_small_seconds(t);
    }
    s.to_string()
}

/// Plain decimal (no scientific notation) for a nonzero magnitude below the
/// six-decimal rounding threshold: leading fractional zeros then either all
/// exact digits (when the reduced denominator has only factors 2 and 5) or up
/// to 12 significant digits. Exact terminating values are never truncated.
fn format_small_seconds(t: &Seconds) -> String {
    let negative = *t.numer() < 0;
    let den = i128::from(*t.denom());
    let mut factor = den;
    while factor % 2 == 0 {
        factor /= 2;
    }
    while factor % 5 == 0 {
        factor /= 5;
    }
    let terminates = factor == 1;
    let mut rem = (*t.numer() as i128).abs();
    let mut frac = String::new();
    let mut leading = true;
    let mut significant = 0usize;
    // A denominator <= i64::MAX terminates in at most 62 fractional digits
    // (2^62); non-terminating values stop after 12 significant digits well
    // before this cap.
    for _ in 0..64 {
        rem *= 10;
        let digit = (rem / den) as u8;
        rem %= den;
        if leading && digit == 0 {
            frac.push('0');
            continue;
        }
        leading = false;
        frac.push(char::from(b'0' + digit));
        significant += 1;
        if rem == 0 || (!terminates && significant >= 12) {
            break;
        }
    }
    let frac = frac.trim_end_matches('0');
    format!("{}0.{frac}", if negative { "-" } else { "" })
}

/// Like [`parse_time`], but allows a leading `-`: an extend target can
/// reach back past time 0 (a gap head inserting space).
pub fn parse_signed_time(input: &str) -> Result<Seconds, TimeError> {
    match input.strip_prefix('-') {
        Some(rest) => Ok(-parse_time(rest)?),
        None => parse_time(input),
    }
}

/// Parse ffprobe's frame-rate strings like "30000/1001".
/// Returns None for unknown ("0/0") or malformed values.
pub fn parse_rate(s: &str) -> Option<Seconds> {
    let (n, d) = s.split_once('/')?;
    let n: i64 = n.parse().ok()?;
    let d: i64 = d.parse().ok()?;
    if n < 0 || d <= 0 {
        return None;
    }
    Some(Seconds::new(n, d))
}

/// Parse a signed `"numerator/denominator"` exact time. `parse_rate` stays
/// non-negative for rates and frame counts; fields whose input must accept a
/// negative value so the model can report it (a crop origin or an audio fade)
/// use this.
pub fn parse_signed_rate(s: &str) -> Option<Seconds> {
    match s.strip_prefix('-') {
        Some(rest) => parse_rate(rest).map(|value| -value),
        None => parse_rate(s),
    }
}

/// A CMX3600-style timecode `HH:MM:SS:FF` (or `;` before the frame field
/// for drop-frame).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timecode {
    /// Hours field.
    pub h: u32,
    /// Minutes field.
    pub m: u32,
    /// Seconds field.
    pub s: u32,
    /// Frame field (0-based within the second).
    pub f: u32,
}

/// Parse `HH:MM:SS:FF` — the frame field may be introduced by `;` (a
/// drop-frame marker in many EDLs).
pub fn parse_timecode(input: &str) -> Result<Timecode, TimeError> {
    let input = input.trim();
    if input.is_empty() {
        return Err(TimeError::Empty);
    }
    let parts: Vec<&str> = input.split([':', ';']).collect();
    if parts.len() != 4 {
        return Err(TimeError::Invalid(input.to_string()));
    }
    let mut n = [0u32; 4];
    for (slot, part) in n.iter_mut().zip(&parts) {
        if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(TimeError::Invalid(input.to_string()));
        }
        *slot = part
            .parse()
            .map_err(|_| TimeError::Invalid(input.to_string()))?;
    }
    Ok(Timecode {
        h: n[0],
        m: n[1],
        s: n[2],
        f: n[3],
    })
}

/// The nominal integer frame rate (29.97 → 30, 59.94 → 60), used to label
/// timecode fields.
pub fn nominal_fps(fps: Seconds) -> i64 {
    // `numer + denom/2` overflows i64 at an extreme accepted rate
    // (`i64::MAX/86400`); the quotient still fits, so compute the rounding
    // step in i128 rather than panicking in `+`.
    let n = i128::from(*fps.numer()) + i128::from(*fps.denom()) / 2;
    let d = i128::from(*fps.denom());
    i64::try_from(n / d).unwrap_or(i64::MAX)
}

/// Convert a timecode to an absolute frame index at `fps`, or `None` when the
/// frame count does not fit `i64` (a 99-hour timecode at an accepted extreme
/// rate). Drop-frame timecodes skip two (or four at 59.94) frame numbers per
/// minute except every tenth minute.
pub fn timecode_to_frames(tc: Timecode, fps: Seconds, drop_frame: bool) -> Option<i64> {
    let nominal = nominal_fps(fps);
    let total_minutes = 60i64
        .checked_mul(i64::from(tc.h))?
        .checked_add(i64::from(tc.m))?;
    let seconds = i64::from(tc.h)
        .checked_mul(3600)?
        .checked_add(i64::from(tc.m).checked_mul(60)?)?
        .checked_add(i64::from(tc.s))?;
    let base = seconds.checked_mul(nominal)?.checked_add(i64::from(tc.f))?;
    if drop_frame {
        let drop: i64 = if nominal == 60 { 4 } else { 2 };
        let dropped = drop.checked_mul(total_minutes.checked_sub(total_minutes / 10)?)?;
        base.checked_sub(dropped)
    } else {
        Some(base)
    }
}

/// Exact seconds for a frame index at `fps`, or `None` when `frames / fps`
/// is not representable (an extreme rate makes the product overflow `i64`).
/// Every caller handles the `None`; there is no unchecked variant to reach
/// for by accident.
pub fn frames_to_seconds(frames: i64, fps: Seconds) -> Option<Seconds> {
    checked_frames_to_seconds(frames, fps)
}

/// Exact seconds for `frame` at `fps`, or the nearest whole second when the
/// grid is finer than `Ratio<i64>` can encode. That is the same nearest-safe
/// bound [`grid_time`] and `Project::last_frame` use: a reader (a render
/// report, a sample window) never panics on a hostile rate. `fps` must be
/// positive; the model validates it.
pub fn frame_to_seconds_nearest(frame: i64, fps: Seconds) -> Seconds {
    frames_to_seconds(frame, fps).unwrap_or_else(|| {
        let t = frame as f64 / secs_f64(&fps);
        Seconds::from_integer(t.round() as i64)
    })
}

/// Half of one frame at `fps`, or `None` when the exact half-frame is not
/// representable. The sampling decode window seeks this much early; dividing
/// `1/fps` directly would double a denominator that is already near `i64`.
pub fn half_frame(fps: Seconds) -> Option<Seconds> {
    checked_div(
        &checked_div(&Seconds::from_integer(1), &fps)?,
        &Seconds::from_integer(2),
    )
}

// ----------------------------------------------------------- checked rationals
//
// `num-rational`'s operators panic on overflow (and wrap in release builds);
// its `checked_*` are `num-traits` methods, which is not a direct dependency.
// These are the exact checked ops the model needs so that a hand-edited
// project or an extreme rate is *refused*, never wrapped or panicked on.

/// `a + b`, or `None` on overflow. Public so readers (a keyed-crop compiler
/// building an authored offset) can turn raw `Ratio` addition into a refusal.
pub fn checked_add(a: &Seconds, b: &Seconds) -> Option<Seconds> {
    ratio_op(a, b, i128::checked_add)
}

/// `a - b`, or `None` on overflow. Public so front-ends can turn an
/// unchecked rational subtraction (which panics in debug builds) into a
/// typed refusal.
pub fn checked_sub(a: &Seconds, b: &Seconds) -> Option<Seconds> {
    ratio_op(a, b, i128::checked_sub)
}

/// `a * b`, or `None` on overflow.
pub(crate) fn checked_mul(a: &Seconds, b: &Seconds) -> Option<Seconds> {
    let n = (*a.numer() as i128).checked_mul(*b.numer() as i128)?;
    let d = (*a.denom() as i128).checked_mul(*b.denom() as i128)?;
    checked_ratio(n, d)
}

/// `a / b`, or `None` on overflow (or a zero divisor). Public so a reader
/// (a render report, a sample window) can build exact sub-frame margins that
/// `Ratio<i64>`'s operators would panic on.
pub fn checked_div(a: &Seconds, b: &Seconds) -> Option<Seconds> {
    if *b.numer() == 0 {
        return None;
    }
    let n = (*a.numer() as i128).checked_mul(*b.denom() as i128)?;
    let d = (*a.denom() as i128).checked_mul(*b.numer() as i128)?;
    checked_ratio(n, d)
}

/// Exact seconds for `frames` at `fps`, or `None` when `frames / fps` is not
/// representable (an extreme rate makes the product overflow `i64`). The
/// implementation behind the public [`frames_to_seconds`], shared by the
/// crossing edit paths so a hand-edited rate refuses, not panics.
pub(crate) fn checked_frames_to_seconds(frames: i64, fps: Seconds) -> Option<Seconds> {
    checked_div(&Seconds::from_integer(frames), &fps)
}

/// `a * b >= 1`, compared exactly by cross-multiplying in `i128`.
///
/// The frame-grid test ("is this span at least one frame?") only needs the
/// comparison, never the product. Computing the product first overflows
/// `Ratio<i64>` for an extreme rate (a tiny fps makes the denominator
/// `dur.den * fps.den` exceed `i64`), so compare the two `i64 × i64`
/// cross-products instead — each fits an `i128`.
pub(crate) fn product_at_least_one(a: &Seconds, b: &Seconds) -> bool {
    let lhs = (*a.numer() as i128) * (*b.numer() as i128);
    let rhs = (*a.denom() as i128) * (*b.denom() as i128);
    lhs >= rhs
}

fn ratio_op(a: &Seconds, b: &Seconds, op: fn(i128, i128) -> Option<i128>) -> Option<Seconds> {
    let an = (*a.numer() as i128).checked_mul(*b.denom() as i128)?;
    let bn = (*b.numer() as i128).checked_mul(*a.denom() as i128)?;
    let n = op(an, bn)?;
    let d = (*a.denom() as i128).checked_mul(*b.denom() as i128)?;
    checked_ratio(n, d)
}

/// Reduce a rational computed in `i128` and fit it back into an `i64`
/// numerator/denominator. The intermediate products can exceed `i64` even
/// when the reduced result is tiny (two close times with large denominators),
/// which used to make `validate` reject a perfectly ordinary sliced clip.
fn checked_ratio(mut n: i128, mut d: i128) -> Option<Seconds> {
    if d == 0 {
        return None;
    }
    if d < 0 {
        n = n.checked_neg()?;
        d = d.checked_neg()?;
    }
    let g = gcd(n.unsigned_abs(), d.unsigned_abs());
    if g > 1 {
        n /= g as i128;
        d /= g as i128;
    }
    Some(Seconds::new(i64::try_from(n).ok()?, i64::try_from(d).ok()?))
}

fn gcd(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    a
}

/// Serde glue: Seconds ↔ "numerator/denominator" strings ("25/2").
/// The project file stays human-readable AND exact — no floats anywhere.
pub mod rational_ser {
    use serde::{Deserialize, Deserializer, Serializer, de};

    use super::{Seconds, parse_rate};

    /// Write `Seconds` as an exact `"numerator/denominator"` string.
    pub fn serialize<S: Serializer>(v: &Seconds, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(&format_args!("{}/{}", v.numer(), v.denom()))
    }

    /// Read an exact `"numerator/denominator"` string.
    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Seconds, D::Error> {
        let s = String::deserialize(d)?;
        parse_rate(&s).ok_or_else(|| de::Error::custom(format!("invalid rational time {s:?}")))
    }

    /// Optional `Seconds` with the same `"n/d"` spelling.
    pub mod option {
        use serde::{Deserialize, Deserializer, Serializer};

        use super::super::Seconds;

        /// Write `None` as absent and `Some` as the rational string.
        pub fn serialize<S: Serializer>(v: &Option<Seconds>, s: S) -> Result<S::Ok, S::Error> {
            match v {
                Some(value) => super::serialize(value, s),
                None => s.serialize_none(),
            }
        }

        /// Read an optional rational string.
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Seconds>, D::Error> {
            Option::<String>::deserialize(d)?
                .map(|value| {
                    super::super::parse_rate(&value).ok_or_else(|| {
                        serde::de::Error::custom(format!("invalid rational time {value:?}"))
                    })
                })
                .transpose()
        }
    }

    /// `Vec<Seconds>` variant for a per-frame time list: every entry is the
    /// same `"n/d"` spelling, so a sample's times hash and round-trip exactly.
    pub mod vec {
        use serde::{Deserialize, Deserializer, Serialize, Serializer};

        use super::super::{Seconds, parse_rate};

        /// Write a slice of times as `"n/d"` strings.
        pub fn serialize<S: Serializer>(v: &[Seconds], s: S) -> Result<S::Ok, S::Error> {
            v.iter()
                .map(|t| format!("{}/{}", t.numer(), t.denom()))
                .collect::<Vec<_>>()
                .serialize(s)
        }

        /// Read a list of `"n/d"` strings.
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<Seconds>, D::Error> {
            Vec::<String>::deserialize(d)?
                .into_iter()
                .map(|value| {
                    parse_rate(&value).ok_or_else(|| {
                        serde::de::Error::custom(format!("invalid rational time {value:?}"))
                    })
                })
                .collect()
        }
    }

    /// A signed `Seconds` for fields that must decode a negative value so
    /// model validation can refuse it (a crop origin or an audio fade). Kept
    /// separate from the non-negative time path used by rates, frame counts
    /// and key offsets.
    pub mod signed {
        use serde::{Deserialize, Deserializer, Serializer, de};

        use super::super::{Seconds, parse_signed_rate};

        /// Write the exact `"numerator/denominator"` spelling, sign included.
        pub fn serialize<S: Serializer>(v: &Seconds, s: S) -> Result<S::Ok, S::Error> {
            super::serialize(v, s)
        }

        /// Read a signed `"numerator/denominator"` string.
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Seconds, D::Error> {
            let s = String::deserialize(d)?;
            parse_signed_rate(&s)
                .ok_or_else(|| de::Error::custom(format!("invalid rational time {s:?}")))
        }
    }

    /// `Option<Seconds>` variant for fields that may be absent.
    pub mod opt {
        use serde::{Deserialize, Deserializer, Serializer, de};

        use super::{Seconds, parse_rate};

        /// Write `Some(t)` as `"n/d"` and `None` as JSON `null`.
        pub fn serialize<S: Serializer>(v: &Option<Seconds>, s: S) -> Result<S::Ok, S::Error> {
            match v {
                Some(t) => super::serialize(t, s),
                None => s.serialize_none(),
            }
        }

        /// Read an optional `"n/d"` string.
        pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Option<Seconds>, D::Error> {
            match Option::<String>::deserialize(d)? {
                None => Ok(None),
                Some(t) => parse_rate(&t)
                    .map(Some)
                    .ok_or_else(|| de::Error::custom(format!("invalid rational time {t:?}"))),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_seconds() {
        assert_eq!(parse_time("12").unwrap(), Seconds::from_integer(12));
    }

    #[test]
    fn decimal_seconds() {
        assert_eq!(parse_time("12.5").unwrap(), Seconds::new(25, 2));
        assert_eq!(parse_time(".5").unwrap(), Seconds::new(1, 2));
    }

    #[test]
    fn a_bare_rational_is_a_time() {
        assert_eq!(
            parse_time("5025333333/1000000").unwrap(),
            Seconds::new(5025333333, 1_000_000)
        );
    }

    #[test]
    fn signed_rates_preserve_the_sign_and_stay_exact() {
        assert_eq!(
            parse_signed_rate("-3/2"),
            Some(Seconds::new(-3, 2)),
            "a crop origin may be negative"
        );
        assert_eq!(parse_signed_rate("3/2"), Some(Seconds::new(3, 2)));
        assert_eq!(parse_signed_rate("--3/2"), None);
        assert_eq!(parse_signed_rate("3/-2"), None);
        assert_eq!(
            parse_rate("-3/2"),
            None,
            "the non-negative path is unchanged"
        );
    }

    #[test]
    fn minutes_and_hours() {
        assert_eq!(parse_time("1:02").unwrap(), Seconds::from_integer(62));
        assert_eq!(parse_time("1:02:03").unwrap(), Seconds::from_integer(3723));
        assert_eq!(parse_time("0:00:01.250").unwrap(), Seconds::new(5, 4));
    }

    #[test]
    fn round_trip_format() {
        assert_eq!(format_seconds(&Seconds::new(25, 2)), "12.5");
        assert_eq!(format_seconds(&Seconds::from_integer(62)), "62");
        assert_eq!(format_seconds(&Seconds::new(1001, 30000)), "0.033367");
    }

    #[test]
    fn format_seconds_keeps_positive_rationals_nonzero() {
        assert_eq!(format_seconds(&Seconds::from_integer(0)), "0");
        assert_eq!(
            format_seconds(&Seconds::new(1, 8_000_000_000)),
            "0.000000000125",
            "a terminating sub-microsecond value keeps its exact decimal"
        );
        assert_eq!(
            format_seconds(&Seconds::new(1, 1_000_000_000_000)),
            "0.000000000001"
        );
        assert_eq!(
            format_seconds(&Seconds::new(1, 1i64 << 40)),
            "0.0000000000009094947017729282379150390625",
            "a terminating value needing >12 significant digits stays exact"
        );
        let tiny = format_seconds(&Seconds::new(1, i64::MAX));
        assert_ne!(tiny, "0", "the smallest positive rational is not zero");
        assert!(tiny.starts_with("0.0000000000000000001"), "{tiny}");
        assert_eq!(
            format_seconds(&Seconds::new(-1, 8_000_000_000)),
            "-0.000000000125",
            "negative tiny values keep the sign"
        );
    }

    #[test]
    fn checked_sub_reduces_large_intermediate_products() {
        // Two close source times can have different large denominators. The
        // cross-products exceed i64 even though their difference is tiny.
        let a = Seconds::new(19_933_371_602, 1_000_000_000);
        let b = Seconds::new(19_933_369_673, 1_000_000_000);
        assert_eq!(
            checked_sub(&a, &b),
            Some(Seconds::new(1_929, 1_000_000_000))
        );
        assert_eq!(
            checked_add(&b, &Seconds::new(1_929, 1_000_000_000)),
            Some(a)
        );
    }

    #[test]
    fn extreme_rates_compare_without_overflowing() {
        // Huge fps: `a * b` would overflow the product's numerator.
        assert!(product_at_least_one(
            &Seconds::from_integer(1),
            &Seconds::new(i64::MAX, 1)
        ));
        // Tiny fps: the product's denominator would overflow.
        assert!(!product_at_least_one(
            &Seconds::from_integer(1),
            &Seconds::new(1, i64::MAX)
        ));
        // An exact half-frame is still refused; one whole frame is accepted.
        assert!(!product_at_least_one(
            &Seconds::new(1, 2),
            &Seconds::from_integer(1)
        ));
        assert!(product_at_least_one(
            &Seconds::from_integer(1),
            &Seconds::from_integer(1)
        ));
    }

    #[test]
    fn checked_frame_conversion_refuses_an_unrepresentable_grid() {
        // One frame at `i64::MAX/86400` fps is 86400/i64::MAX s: a tiny but
        // representable duration.
        let fps = Seconds::new(i64::MAX, 86400);
        assert_eq!(
            checked_frames_to_seconds(1, fps),
            Some(Seconds::new(86400, i64::MAX))
        );
        // `(i64::MAX - 1) * 86400` does not fit i64, so the frame count is
        // refused rather than wrapping (or panicking in `Ratio`).
        assert_eq!(checked_frames_to_seconds(i64::MAX - 1, fps), None);
        // The same frame count at 1 fps is ordinary.
        assert_eq!(
            checked_frames_to_seconds(i64::MAX, Seconds::from_integer(1)),
            Some(Seconds::from_integer(i64::MAX))
        );
    }

    #[test]
    fn rejects_garbage() {
        for bad in ["", "  ", "abc", "-5", "1:2:3:4", "1..2", "12.", "1.5.2"] {
            assert!(parse_time(bad).is_err(), "should reject {bad:?}");
        }
        // Folding `hours * 60` must not overflow `Ratio<i64>` (debug panic /
        // release wrap): an absurd hour field is a typed `TooLarge`.
        assert_eq!(
            parse_time("9223372036854775807:00:00"),
            Err(TimeError::TooLarge)
        );
        assert_eq!(
            parse_signed_time("-9223372036854775807:00:00"),
            Err(TimeError::TooLarge)
        );
    }

    #[test]
    fn frame_rates() {
        assert_eq!(parse_rate("30000/1001"), Some(Seconds::new(30000, 1001)));
        assert_eq!(parse_rate("30/1"), Some(Seconds::from_integer(30)));
        assert_eq!(parse_rate("0/0"), None);
        assert_eq!(parse_rate("nonsense"), None);
    }

    #[test]
    fn parses_timecodes() {
        assert_eq!(
            parse_timecode("01:00:00:00").unwrap(),
            Timecode {
                h: 1,
                m: 0,
                s: 0,
                f: 0
            }
        );
        // `;` introduces the frame field in many EDLs.
        assert_eq!(
            parse_timecode("00:00:05;12").unwrap(),
            Timecode {
                h: 0,
                m: 0,
                s: 5,
                f: 12
            }
        );
        for bad in ["", "1:2:3", "00:00:00", "aa:bb:cc:dd", "00:00:00:0x"] {
            assert!(parse_timecode(bad).is_err(), "should reject {bad:?}");
        }
    }

    #[test]
    fn timecode_frames_non_drop() {
        let fps = Seconds::from_integer(30);
        assert_eq!(nominal_fps(fps), 30);
        let tc = parse_timecode("00:00:01:15").unwrap();
        assert_eq!(timecode_to_frames(tc, fps, false), Some(45));
    }

    #[test]
    fn timecode_frames_drop() {
        // 29.97 drop-frame: 2 frames dropped each minute except every 10th.
        let fps = Seconds::new(30000, 1001);
        assert_eq!(nominal_fps(fps), 30);
        let tc = parse_timecode("00:01:00;02").unwrap();
        assert_eq!(timecode_to_frames(tc, fps, true), Some(1800));
        let tc = parse_timecode("00:10:00;00").unwrap();
        assert_eq!(timecode_to_frames(tc, fps, true), Some(17982));
        assert_eq!(frames_to_seconds(30, fps), Some(Seconds::new(1001, 1000)));
    }

    #[test]
    fn public_frame_conversion_refuses_an_unrepresentable_grid() {
        // The public conversion is the checked one: one frame at this rate is
        // a tiny but representable duration; a huge frame count would need a
        // numerator wider than `i64`.
        let fps = Seconds::new(i64::MAX, 86400);
        assert_eq!(
            frames_to_seconds(1, fps),
            Some(Seconds::new(86400, i64::MAX))
        );
        assert_eq!(frames_to_seconds(i64::MAX - 1, fps), None);
    }

    #[test]
    fn nearest_frame_seconds_falls_back_to_a_whole_second() {
        // A tiny rate makes `frame / rate` overflow i64; the reader lands on
        // the nearest whole second instead of panicking in `Ratio`.
        let tiny = Seconds::new(1, i64::MAX);
        assert_eq!(
            frame_to_seconds_nearest(2, tiny),
            Seconds::from_integer(i64::MAX)
        );
        // An ordinary grid stays exact.
        assert_eq!(
            frame_to_seconds_nearest(45, Seconds::from_integer(30)),
            Seconds::new(3, 2)
        );
    }

    #[test]
    fn half_frame_stays_exact_at_an_extreme_rate() {
        // `1/fps` is representable, but halving its denominator directly would
        // overflow; the checked division reduces first.
        let fps = Seconds::new(i64::MAX, 86400);
        assert_eq!(
            half_frame(fps),
            Some(Seconds::new(43200, i64::MAX)),
            "half a frame, exactly"
        );
        assert_eq!(
            half_frame(Seconds::from_integer(30)),
            Some(Seconds::new(1, 60))
        );
    }

    #[test]
    fn a_99_hour_timecode_is_refused_at_an_extreme_rate() {
        let tc = parse_timecode("99:00:00:00").unwrap();
        assert_eq!(
            timecode_to_frames(tc, Seconds::from_integer(30), false),
            Some(99 * 3600 * 30)
        );
        // `99 * 3600` seconds times a nominal rate near `i64::MAX / 86400`
        // cannot fit i64: refuse rather than panic (or wrap in release).
        let fps = Seconds::new(i64::MAX, 86400);
        assert_eq!(timecode_to_frames(tc, fps, false), None);
    }
}
