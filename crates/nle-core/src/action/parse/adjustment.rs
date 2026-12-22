//! The `adjustment` verb: add a transparent effect layer on a video track.
//! Length is required (`--dur T` or `--frames N`), matching `:text add`.

use super::super::{Action, AdjustmentLen};
use super::values::{opt_i64, opt_time, parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

const USAGE: &str = ":adjustment add --at T (--dur T | --frames N) [--track N]";

/// Parse `:adjustment add …`.
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let sub = f
        .positional()
        .ok_or_else(|| ParseError::Invalid(format!("usage: {USAGE}")))?;
    if sub != "add" {
        return Err(ParseError::Invalid(format!(
            ":adjustment expects add, got {sub:?}"
        )));
    }
    let at = parse_at(f, d)?;
    let len = match (opt_i64(f, "frames")?, opt_time(f, "dur")?) {
        (Some(_), Some(_)) => {
            return Err(ParseError::Invalid(
                "use either --frames N or --dur T".to_string(),
            ));
        }
        (Some(n), None) => AdjustmentLen::Frames(n),
        (None, Some(s)) => AdjustmentLen::Seconds(s),
        (None, None) => {
            return Err(ParseError::Invalid(
                "an adjustment needs a length — pass --dur T or --frames N".to_string(),
            ));
        }
    };
    match len {
        AdjustmentLen::Frames(n) if n < 1 => {
            return Err(ParseError::Invalid(
                "an adjustment needs at least one frame".to_string(),
            ));
        }
        AdjustmentLen::Seconds(s) if s <= 0.0 => {
            return Err(ParseError::Invalid(
                "an adjustment needs a positive length".to_string(),
            ));
        }
        _ => {}
    }
    let track = parse_track(f, d)?;
    f.finish(USAGE)?;
    Ok(Action::AddAdjustment { track, at, len })
}
