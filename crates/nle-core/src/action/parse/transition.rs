//! The `transition` verb: add a blend at a cut or retime the one already
//! there.

use crate::timeline::TransitionKind;

use super::super::{Action, DEFAULT_TRANSITION_FRAMES, TransitionLen};
use super::values::{opt_f64, opt_i64, opt_time, parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:transition …` into an [`Action`].
pub(super) fn parse(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (a, t) = (parse_at(f, d)?, parse_track(f, d)?);
    let kind = match f.positional().as_deref() {
        None | Some("dissolve") => TransitionKind::Dissolve,
        Some("fade") => TransitionKind::FadeBlack,
        Some(other) => {
            return Err(ParseError::Invalid(format!(
                "unknown kind {other:?} — use dissolve or fade"
            )));
        }
    };
    let len = match (
        opt_i64(f, "frames")?,
        opt_time(f, "dur")?,
        opt_f64(f, "percent")?,
    ) {
        (Some(_), Some(_), _) | (Some(_), _, Some(_)) | (_, Some(_), Some(_)) => {
            return Err(ParseError::Invalid(
                "use only one of --frames N, --dur T, or --percent P".to_string(),
            ));
        }
        (Some(n), None, None) if n <= 0 => {
            return Err(ParseError::Invalid(format!(
                "transition length must be positive (got {n} frames)"
            )));
        }
        (Some(n), None, None) => TransitionLen::Frames(n),
        (None, Some(s), None) if !s.is_finite() || s <= 0.0 => {
            return Err(ParseError::Invalid(format!(
                "transition length must be positive (got {s} s)"
            )));
        }
        (None, Some(s), None) => TransitionLen::Seconds(s),
        (None, None, Some(p)) => {
            if !p.is_finite() || p <= 0.0 {
                return Err(ParseError::Invalid(format!(
                    "transition percent must be positive (got {p})"
                )));
            }
            TransitionLen::Percent(p)
        }
        (None, None, None) => TransitionLen::Frames(DEFAULT_TRANSITION_FRAMES),
    };
    f.finish(
        ":transition [dissolve|fade] [--at T] [--track N] \
             [--frames N | --dur T | --percent P]",
    )?;
    Ok(Action::Transition {
        track: t,
        at: a,
        kind,
        len,
    })
}
