//! The trim verbs: moving an in/out edge, and splitting a clip at a cut.

use super::super::{Action, TrimTarget};
use super::values::{opt_segment_id, opt_usize, parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

/// `--clip N` / `--seg N` — at most one stable trim addressee.
fn trim_target(f: &mut Flags) -> Result<Option<TrimTarget>, ParseError> {
    let clip = opt_segment_id(f, "clip")?;
    let seg = opt_usize(f, "seg")?;
    match (clip, seg) {
        (Some(_), Some(_)) => Err(ParseError::Invalid(
            "trim: use only one of --clip/--seg".to_string(),
        )),
        (Some(id), None) => Ok(Some(TrimTarget::Clip(id.get()))),
        (None, Some(index)) => Ok(Some(TrimTarget::Segment(index))),
        (None, None) => Ok(None),
    }
}

const USAGE: &str = ":trim-in|out [--at T] [--track N] [--clip N | --seg N] [--ripple]";

/// Parse `:trim-in …`.
pub(super) fn trim_in(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (a, t, r, target) = (
        parse_at(f, d)?,
        parse_track(f, d)?,
        f.take_bool("ripple"),
        trim_target(f)?,
    );
    f.finish(USAGE)?;
    Ok(Action::TrimIn {
        track: t,
        at: a,
        ripple: r,
        target,
    })
}

/// Parse `:trim-out …`.
pub(super) fn trim_out(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (a, t, r, target) = (
        parse_at(f, d)?,
        parse_track(f, d)?,
        f.take_bool("ripple"),
        trim_target(f)?,
    );
    f.finish(USAGE)?;
    Ok(Action::TrimOut {
        track: t,
        at: a,
        ripple: r,
        target,
    })
}

/// Parse `:split …`.
pub(super) fn split(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let (a, t) = (parse_at(f, d)?, parse_track(f, d)?);
    f.finish(":split [--at T] [--track N]")?;
    Ok(Action::Split { track: t, at: a })
}

/// Parse `:split-all [--at T]`.
pub(super) fn split_all(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let a = parse_at(f, d)?;
    f.finish(":split-all [--at T]")?;
    Ok(Action::SplitAll { at: a })
}
