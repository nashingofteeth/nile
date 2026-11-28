//! The `gap` verb: insert a gap by frame count or duration.

use super::super::{Action, GapLen};
use super::values::{opt_time, opt_usize, parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:gap …`.
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
        let (a, t) = (parse_at(f, d)?, parse_track(f, d)?);
        let len = match (opt_usize(f, "frames")?, opt_time(f, "dur")?) {
            (Some(_), Some(_)) => {
                return Err(ParseError::Invalid(
                    "use either --frames N or --dur T".to_string(),
                ));
            }
            (Some(n), None) => GapLen::Frames(n as i64),
            (None, Some(s)) => GapLen::Seconds(s),
            (None, None) => GapLen::Frames(1),
        };
        match len {
            GapLen::Frames(n) if n < 1 => {
                return Err(ParseError::Invalid(
                    "a gap needs at least one frame".to_string(),
                ));
            }
            GapLen::Seconds(s) if s <= 0.0 => {
                return Err(ParseError::Invalid(
                    "a gap needs a positive length".to_string(),
                ));
            }
            _ => {}
        }
        f.finish(":gap [--at T] [--frames N | --dur T] [--track N]")?;
        Ok(Action::InsertGap {
            track: t,
            at: a,
            len,
        })
}
