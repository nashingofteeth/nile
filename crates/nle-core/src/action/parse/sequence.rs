//! The sequence verbs: delete, yank and paste, including whole-segment
//! ranges. These act on the shared register and are the range analogues of
//! the plain clip edits.

use super::super::Action;
use super::values::{opt_seg_range, parse_at, parse_target, parse_track, reject_target_flags};
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:delete …`.
pub(super) fn delete(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let t = parse_track(f, d)?;
    let r = f.take_bool("ripple");
    let lift = f.take_bool("lift");
    if let Some((start, end)) = opt_seg_range(f, ":delete")? {
        reject_target_flags(f, ":delete")?;
        if r {
            return Err(ParseError::Invalid(
                ":delete range already ripples (Extract) — use --lift to leave a gap".to_string(),
            ));
        }
        f.finish(
            ":delete [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N] [--ripple | --lift]",
        )?;
        return Ok(Action::DeleteRange {
            track: t,
            start,
            end,
            ripple: !lift,
        });
    }
    if lift {
        return Err(ParseError::Invalid(
            "--lift needs a range (--from-seg/--to-seg); a single delete uses --ripple".to_string(),
        ));
    }
    let target = parse_target(f, d, "what to delete")?;
    f.finish(
        ":delete [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N] [--ripple]",
    )?;
    Ok(Action::Delete {
        track: t,
        target,
        ripple: r,
    })
}

/// Parse `:yank …`.
pub(super) fn yank(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let t = parse_track(f, d)?;
    if let Some((start, end)) = opt_seg_range(f, ":yank")? {
        reject_target_flags(f, ":yank")?;
        f.finish(":yank [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N]")?;
        return Ok(Action::YankRange {
            track: t,
            start,
            end,
        });
    }
    let target = parse_target(f, d, "what to yank")?;
    f.finish(":yank [--from-seg A --to-seg B | --at T | --clip N | --seg N] [--track N]")?;
    Ok(Action::Yank { track: t, target })
}

/// Parse `:paste …`.
pub(super) fn paste(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let range = f.take_bool("range");
    let ripple = f.take_bool("ripple");
    let (a, t) = (parse_at(f, d)?, parse_track(f, d)?);
    if range && ripple {
        return Err(ParseError::Invalid(
            ":paste --range is already ripple — drop --ripple".to_string(),
        ));
    }
    f.finish(":paste [--at T] [--track N] [--range | --ripple]")?;
    if range {
        Ok(Action::PasteRange { track: t, at: a })
    } else {
        Ok(Action::Paste {
            track: t,
            at: a,
            ripple,
            segment: None,
        })
    }
}
