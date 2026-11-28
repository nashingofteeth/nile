//! The trim verbs: moving an in/out edge, and splitting a clip at a cut.

use super::super::Action;
use super::values::{parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:trim-in …`.
pub(super) fn trim_in(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
        let (a, t, r) = (
            parse_at(f, d)?,
            parse_track(f, d)?,
            f.take_bool("ripple"),
        );
        f.finish(":trim-in [--at T] [--track N] [--ripple]")?;
        Ok(Action::TrimIn {
            track: t,
            at: a,
            ripple: r,
        })
}

/// Parse `:trim-out …`.
pub(super) fn trim_out(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
        let (a, t, r) = (
            parse_at(f, d)?,
            parse_track(f, d)?,
            f.take_bool("ripple"),
        );
        f.finish(":trim-out [--at T] [--track N] [--ripple]")?;
        Ok(Action::TrimOut {
            track: t,
            at: a,
            ripple: r,
        })
}

/// Parse `:split …`.
pub(super) fn split(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
        let (a, t) = (parse_at(f, d)?, parse_track(f, d)?);
        f.finish(":split [--at T] [--track N]")?;
        Ok(Action::Split { track: t, at: a })
}
