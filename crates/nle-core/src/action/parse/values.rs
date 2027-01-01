//! Shared value parsers: flags into numbers, times and targets.
//!
//! Every verb family reads the same `--at`/`--track`/`--seg` vocabulary, so
//! the defaults, the 1-based track rule and the "exactly one target" check
//! live here rather than being repeated per family.

use serde::de::DeserializeOwned;

use crate::expect::TimeRange;
use crate::project::{SegmentId, TrackNo};
use crate::time::{Seconds, format_seconds, parse_signed_time, secs_f64};

use super::super::Target;
use super::{Flags, ParseDefaults, ParseError};

pub(super) fn opt_time(f: &mut Flags, name: &str) -> Result<Option<f64>, ParseError> {
    match f.take(name) {
        Some(v) => parse_pos(&v).map(Some),
        None => Ok(None),
    }
}

pub(super) fn opt_usize(f: &mut Flags, name: &str) -> Result<Option<usize>, ParseError> {
    match f.take(name) {
        Some(v) => v
            .parse::<usize>()
            .map(Some)
            .map_err(|_| ParseError::Invalid(format!("--{name} expects a number, got {v:?}"))),
        None => Ok(None),
    }
}

pub(super) fn opt_u32(f: &mut Flags, name: &str) -> Result<Option<u32>, ParseError> {
    match f.take(name) {
        Some(v) => v
            .parse::<u32>()
            .map(Some)
            .map_err(|_| ParseError::Invalid(format!("--{name} expects a number, got {v:?}"))),
        None => Ok(None),
    }
}

/// `--clip N`: a legal segment id (`1..=u32::MAX - 1`).
pub(super) fn default_segment_id(fallback: Option<u32>) -> Result<Option<SegmentId>, ParseError> {
    match fallback {
        Some(id) => SegmentId::new(id)
            .map(Some)
            .map_err(|error| ParseError::Invalid(format!("--clip: {error}"))),
        None => Ok(None),
    }
}

pub(super) fn opt_segment_id(f: &mut Flags, name: &str) -> Result<Option<SegmentId>, ParseError> {
    match opt_u32(f, name)? {
        Some(id) => SegmentId::new(id)
            .map(Some)
            .map_err(|error| ParseError::Invalid(format!("--{name}: {error}"))),
        None => Ok(None),
    }
}

/// A signed count (`--tolerance-frames`, `--min-frames`, `--frames`). `i64`,
/// because the model's tolerance fields are `i64` and a negative is a payload
/// the check validation refuses with its own message.
pub(super) fn opt_i64(f: &mut Flags, name: &str) -> Result<Option<i64>, ParseError> {
    match f.take(name) {
        Some(v) => v
            .parse::<i64>()
            .map(Some)
            .map_err(|_| ParseError::Invalid(format!("--{name} expects a number, got {v:?}"))),
        None => Ok(None),
    }
}

/// A percentage or fraction (`--max-move`, `--margin`, `--min-coverage`).
pub(super) fn opt_f64(f: &mut Flags, name: &str) -> Result<Option<f64>, ParseError> {
    match f.take(name) {
        Some(v) => v
            .parse::<f64>()
            .map(Some)
            .map_err(|_| ParseError::Invalid(format!("--{name} expects a number, got {v:?}"))),
        None => Ok(None),
    }
}

/// Inclusive whole-segment range: `--from-seg A --to-seg B` (0-based, as
/// printed by `nile show`). Both or neither; the two forms are validated by
/// the caller.
pub(super) fn opt_seg_range(
    f: &mut Flags,
    usage: &str,
) -> Result<Option<(usize, usize)>, ParseError> {
    let from = opt_usize(f, "from-seg")?;
    let to = opt_usize(f, "to-seg")?;
    match (from, to) {
        (None, None) => Ok(None),
        (Some(a), Some(b)) if a <= b => Ok(Some((a, b))),
        (Some(_), Some(_)) => Err(ParseError::Invalid(format!(
            "{usage}: --from-seg must not be greater than --to-seg"
        ))),
        _ => Err(ParseError::Invalid(format!(
            "{usage}: pass both --from-seg and --to-seg for a range"
        ))),
    }
}

/// A range cannot be mixed with a single-target selector.
pub(super) fn reject_target_flags(f: &mut Flags, usage: &str) -> Result<(), ParseError> {
    let at = opt_time(f, "at")?;
    let clip = opt_segment_id(f, "clip")?;
    let seg = opt_usize(f, "seg")?;
    if at.is_some() || clip.is_some() || seg.is_some() {
        return Err(ParseError::Invalid(format!(
            "{usage}: use --from-seg/--to-seg or --at/--clip/--seg, not both"
        )));
    }
    Ok(())
}

/// Exact rational seconds for a model time (no float round-trip).
pub(super) fn parse_exact(s: &str) -> Result<Seconds, ParseError> {
    parse_signed_time(s).map_err(|e| ParseError::Invalid(format!("invalid time {s:?} ({e})")))
}

/// Seconds or timecode, optionally negative (a gap head reaches back
/// past time 0).
pub(super) fn parse_pos(s: &str) -> Result<f64, ParseError> {
    parse_signed_time(s)
        .map(|t| secs_f64(&t))
        .map_err(|e| ParseError::Invalid(format!("invalid time {s:?} ({e})")))
}

/// `--at T`, falling back to the front-end's playhead default.
pub(super) fn parse_at(f: &mut Flags, d: &ParseDefaults) -> Result<f64, ParseError> {
    match opt_time(f, "at")? {
        Some(t) => Ok(t),
        None => {
            d.at.ok_or_else(|| ParseError::Invalid("no position given — pass --at T".to_string()))
        }
    }
}

/// `--at`/`--clip`/`--seg` — exactly one, falling back to the front-end's
/// defaults (`--at` → playhead, `--clip` → clip under it).
pub(super) fn parse_target(
    f: &mut Flags,
    d: &ParseDefaults,
    usage: &str,
) -> Result<Target, ParseError> {
    let at = opt_time(f, "at")?;
    let clip = opt_segment_id(f, "clip")?;
    let seg = opt_usize(f, "seg")?;
    let given = [at.is_some(), clip.is_some(), seg.is_some()]
        .iter()
        .filter(|g| **g)
        .count();
    if given > 1 {
        return Err(ParseError::Invalid(format!(
            "use only one of --at/--clip/--seg — {usage}"
        )));
    }
    if let Some(t) = at {
        return Ok(Target::At(t));
    }
    if let Some(c) = clip {
        return Ok(Target::Clip(c.get()));
    }
    if let Some(s) = seg {
        return Ok(Target::Segment(s));
    }
    if let Some(t) = d.at {
        return Ok(Target::At(t));
    }
    if let Some(c) = default_segment_id(d.clip)? {
        return Ok(Target::Clip(c.get()));
    }
    Err(ParseError::Invalid(format!(
        "no position given — pass --at T, --clip N, or --seg N ({usage})"
    )))
}

/// `--track N` (1-based, matching `nile track ls` and the v1/a1 labels),
/// defaulting to the front-end's active track.
pub(super) fn parse_track(f: &mut Flags, d: &ParseDefaults) -> Result<usize, ParseError> {
    match opt_usize(f, "track")? {
        Some(n) => parse_track_no(n, "--track").map(TrackNo::index),
        None => Ok(d.track),
    }
}

/// Parse a 1-based track number into the validated [`TrackNo`] type.
pub(super) fn parse_track_no(n: usize, what: &str) -> Result<TrackNo, ParseError> {
    TrackNo::from_one_based(n, what).map_err(ParseError::Invalid)
}

/// A 1-based CLI index → 0-based model index.
pub(super) fn zero_based(n: usize, what: &str) -> Result<usize, ParseError> {
    parse_track_no(n, what).map(TrackNo::index)
}

/// Parse a comma-separated list of `START:END` half-open time ranges using the
/// same time spelling as every catalog action (`--at`, `--out`, `--to`).
///
/// The CLI's `transcribe --ranges` reuses the catalog's `parse_signed_time` and
/// this parser; `START..END` is accepted too, so a timecode-like value can name
/// its ends without competing with the `:` separator. Empty parts, negative
/// starts, reversed/empty spans and unparsable times are typed refusals. The
/// result is sorted and merged, so `0:2,1:3` and `0:3` produce one sidecar
/// argument and one cache key.
pub fn parse_time_ranges(s: &str) -> Result<Vec<TimeRange>, ParseError> {
    let mut ranges = Vec::new();
    for part in s.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err(ParseError::Invalid(format!(
                "--ranges has an empty range in {s:?}"
            )));
        }
        let (start, end) = part
            .split_once("..")
            .or_else(|| part.split_once(':'))
            .ok_or_else(|| {
                ParseError::Invalid(format!("--ranges expects START:END, got {part:?}"))
            })?;
        let start = parse_signed_time(start).map_err(|e| {
            ParseError::Invalid(format!("--ranges start {start:?} is not a time ({e})"))
        })?;
        let end = parse_signed_time(end).map_err(|e| {
            ParseError::Invalid(format!("--ranges end {end:?} is not a time ({e})"))
        })?;
        ranges.push(TimeRange { start, end });
    }
    if ranges.is_empty() {
        return Err(ParseError::Invalid(
            "--ranges needs at least one START:END range".to_string(),
        ));
    }
    normalize_time_ranges(&ranges).map_err(|error| match error {
        ParseError::Invalid(message) => ParseError::Invalid(format!("--ranges: {message}")),
        other => other,
    })
}

/// Validate, sort and merge half-open time ranges. The CLI parser and the
/// serve request share this, so a hand-written wire payload cannot reach the
/// sidecar with a reversed range (which `transcribe.py` would silently turn
/// back into the whole file) or with two spellings of one covered window.
pub fn normalize_time_ranges(ranges: &[TimeRange]) -> Result<Vec<TimeRange>, ParseError> {
    for range in ranges {
        if range.start < Seconds::from_integer(0) {
            return Err(ParseError::Invalid(format!(
                "range {} has a negative start",
                range_label(range)
            )));
        }
        if range.end <= range.start {
            return Err(ParseError::Invalid(format!(
                "range {}: end must be after start",
                range_label(range)
            )));
        }
    }
    let mut sorted = ranges.to_vec();
    sorted.sort_by(|a, b| a.start.cmp(&b.start).then(a.end.cmp(&b.end)));
    let mut merged: Vec<TimeRange> = Vec::with_capacity(sorted.len());
    for range in sorted {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => {
                if range.end > last.end {
                    last.end = range.end;
                }
            }
            _ => merged.push(range),
        }
    }
    Ok(merged)
}

fn range_label(range: &TimeRange) -> String {
    format!(
        "{}:{}",
        format_seconds(&range.start),
        format_seconds(&range.end)
    )
}

/// A user-facing speed percentage (`100` = normal, `50` = half, `200` = 2×).
///
/// Distinct from the model's `Seconds` rate (`1` = normal): the newtype keeps
/// percentage and rate from being confused at the CLI/TUI boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpeedPercent(Seconds);

impl SpeedPercent {
    /// Parse a positive decimal percentage exactly (no `f64` round-trip).
    pub fn parse(s: &str) -> Result<Self, ParseError> {
        let bad = || ParseError::Invalid(format!("invalid speed {s:?} (try 100, 200, or 50)"));
        let positive = || ParseError::Invalid(format!("speed must be positive (got {s:?})"));
        let unsigned = s.strip_prefix('+').unwrap_or(s);
        let (negative, body) = match unsigned.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, unsigned),
        };
        if body.is_empty() {
            return Err(bad());
        }
        let (whole, frac) = match body.split_once('.') {
            Some((w, f)) => (w, f),
            None => (body, ""),
        };
        if whole.is_empty() && frac.is_empty() {
            return Err(bad());
        }
        if !whole.bytes().all(|b| b.is_ascii_digit())
            || !frac.bytes().all(|b| b.is_ascii_digit())
            || (body.contains('.') && frac.is_empty())
        {
            return Err(bad());
        }
        let whole: i64 = if whole.is_empty() {
            0
        } else {
            whole.parse().map_err(|_| bad())?
        };
        let scale = 10i64.checked_pow(frac.len() as u32).ok_or_else(bad)?;
        let frac: i64 = if frac.is_empty() {
            0
        } else {
            frac.parse().map_err(|_| bad())?
        };
        let numerator = whole
            .checked_mul(scale)
            .and_then(|w| w.checked_add(frac))
            .ok_or_else(bad)?;
        scale.checked_mul(100).ok_or_else(bad)?;
        if negative || numerator == 0 {
            return Err(positive());
        }
        let percent = Seconds::new(numerator, scale);
        if crate::time::checked_div(&percent, &Seconds::from_integer(100)).is_none() {
            return Err(bad());
        }
        Ok(Self(percent))
    }

    /// The percentage itself (`100` = normal).
    pub fn percent(self) -> Seconds {
        self.0
    }

    /// Convert to the model's rate (`percent / 100`, so `1` = normal).
    pub fn rate(self) -> Seconds {
        crate::time::checked_div(&self.0, &Seconds::from_integer(100))
            .expect("SpeedPercent::parse guarantees a representable rate")
    }
}

/// A speed percentage: `100` = normal, `50` = half, `200` = double. Returns
/// the model's rate (`percent / 100`, so 1 = normal) parsed from the decimal
/// text directly into an exact rational — going through `f64`
/// (`approximate_float`) turned `0.7` into a huge binary fraction instead of
/// `7/1000`. The one parser shared by the `:cmd` grammar and the CLI's
/// `speed` argument.
pub fn parse_speed_percent(s: &str) -> Result<Seconds, ParseError> {
    SpeedPercent::parse(s).map(SpeedPercent::rate)
}

/// Parse a JSON-valued flag. Both the shell (already unquoted) and the
/// `:cmd` parity harness (where argv tokens may carry outer quotes) reach
/// this with either shape, so strip one matching outer quote pair first.
pub(super) fn parse_json<T: DeserializeOwned>(raw: &str, what: &str) -> Result<T, ParseError> {
    let trimmed = raw.trim();
    let inner = if trimmed.len() >= 2
        && ((trimmed.starts_with('\'') && trimmed.ends_with('\''))
            || (trimmed.starts_with('"') && trimmed.ends_with('"')))
    {
        &trimmed[1..trimmed.len() - 1]
    } else {
        trimmed
    };
    serde_json::from_str(inner)
        .map_err(|e| ParseError::Invalid(format!("{what} is not valid JSON: {e}")))
}
