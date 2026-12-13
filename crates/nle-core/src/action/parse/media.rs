//! The `media` and `track` verbs: asset removal and track list changes.

use crate::timeline::TrackKind;

use super::super::Action;
use super::values::zero_based;
use super::{Flags, ParseDefaults, ParseError};

/// Parse `:media …`.
pub(super) fn parse_media(f: &mut Flags, _d: &ParseDefaults) -> Result<Action, ParseError> {
    match f.positional().as_deref() {
        Some("rm") | Some("remove") => {
            let raw = f
                .positional()
                .ok_or_else(|| ParseError::Invalid("usage: :media rm ID".to_string()))?;
            let id = raw.parse::<u32>().map_err(|_| {
                ParseError::Invalid(format!(":media rm expects an asset id, got {raw:?}"))
            })?;
            f.finish(":media rm ID")?;
            Ok(Action::AssetRm { id })
        }
        Some("ls") => Err(ParseError::Unknown("media ls".to_string())),
        _ => Err(ParseError::Invalid(
            "usage: :media ls · :media rm ID".to_string(),
        )),
    }
}

/// Parse `:track …`.
pub(super) fn parse_track(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let sub = f
        .positional()
        .ok_or_else(|| ParseError::Invalid(TRACK_USAGE.to_string()))?;
    match sub.as_str() {
        "add" => {
            let kind = match f.positional().as_deref() {
                Some("video") => TrackKind::Video,
                Some("audio") => TrackKind::Audio,
                _ => {
                    return Err(ParseError::Invalid(
                        "usage: :track add video|audio".to_string(),
                    ));
                }
            };
            f.finish(":track add video|audio")?;
            Ok(Action::TrackAdd { kind })
        }
        "mute" => {
            let track = match f.positional() {
                Some(n) => {
                    let n = n.parse::<usize>().map_err(|_| {
                        ParseError::Invalid(format!(":track mute expects a number, got {n:?}"))
                    })?;
                    zero_based(n, ":track mute [N]")?
                }
                None => d.track,
            };
            f.finish(":track mute [N]")?;
            Ok(Action::TrackMute { track })
        }
        "sync" => {
            let raw = f
                .positional()
                .ok_or_else(|| ParseError::Invalid("usage: :track sync N on|off".to_string()))?;
            let n: usize = raw.parse().map_err(|_| {
                ParseError::Invalid(format!(":track sync expects a number, got {raw:?}"))
            })?;
            let sync = match f.positional().as_deref() {
                Some("on") => true,
                Some("off") => false,
                Some(other) => {
                    return Err(ParseError::Invalid(format!(
                        ":track sync expects on|off, got {other:?}"
                    )));
                }
                None => {
                    return Err(ParseError::Invalid(
                        "usage: :track sync N on|off".to_string(),
                    ));
                }
            };
            f.finish(":track sync N on|off")?;
            Ok(Action::TrackSync {
                track: zero_based(n, ":track sync N on|off")?,
                sync,
            })
        }
        "rm" | "remove" => {
            let raw = f
                .positional()
                .ok_or_else(|| ParseError::Invalid(TRACK_USAGE.to_string()))?;
            let n: usize = raw.parse().map_err(|_| {
                ParseError::Invalid(format!(":track rm expects a number, got {raw:?}"))
            })?;
            f.finish(":track rm N")?;
            Ok(Action::TrackRm {
                track: zero_based(n, ":track rm N")?,
            })
        }
        "ls" => Err(ParseError::Unknown("track ls".to_string())),
        other => Err(ParseError::Invalid(format!(
            "unknown :track subcommand {other:?} — add · mute · sync · rm · ls"
        ))),
    }
}

/// Flags for `--track` subcommands (`add`/`mute`/`sync`/`rm`/`ls`).
pub const TRACK_USAGE: &str = "usage: :track add video|audio · :track mute [N] · :track sync N on|off · :track rm N · :track ls";
