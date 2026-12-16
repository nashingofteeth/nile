//! The `replace-range` verb: swap an interval for explicit segments.

use crate::timeline::Segment;

use super::super::Action;
use super::values::{parse_json, parse_pos, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:replace-range --at T --to T --segments JSON [--track N]`.
pub(super) fn replace_range(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let track = parse_track(f, d)?;
    let start = match f.take("at") {
        Some(v) => parse_pos(&v)?,
        None => {
            return Err(ParseError::Invalid(
                "replace-range needs --at T".to_string(),
            ));
        }
    };
    let end = match f.take("to") {
        Some(v) => parse_pos(&v)?,
        None => {
            return Err(ParseError::Invalid(
                "replace-range needs --to T".to_string(),
            ));
        }
    };
    let raw = f
        .take("segments")
        .ok_or_else(|| ParseError::Invalid("replace-range needs --segments JSON".to_string()))?;
    let segments: Vec<Segment> = parse_json(&raw, "--segments")?;
    f.finish(":replace-range --at T --to T --segments JSON [--track N]")?;
    Ok(Action::ReplaceRange {
        track,
        start,
        end,
        segments,
    })
}
