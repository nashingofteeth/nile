//! Linked A/V and multi-cam verbs: `:add-linked`, `:link`, `:unlink`.

use crate::timeline::Segment;

use super::super::Action;
use super::values::{default_segment_id, opt_segment_id, opt_usize, parse_at, parse_track};
use super::{Flags, ParseDefaults, ParseError};

const ADD_USAGE: &str = ":add-linked --track N --audio-track N [--at T] --video JSON --audio JSON";

/// Parse `:add-linked …`: a pure-model spelling of the process command
/// `:add --linked` (which probes the file and builds the same action).
pub(super) fn add_linked(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let track = parse_track(f, d)?;
    let audio_track = match opt_usize(f, "audio-track")? {
        Some(n) => crate::project::TrackNo::from_one_based(n, "--audio-track")
            .map(crate::project::TrackNo::index)
            .map_err(ParseError::Invalid)?,
        None => {
            return Err(ParseError::Invalid(
                "--audio-track N is required (1-based)".to_string(),
            ));
        }
    };
    if audio_track == track {
        return Err(ParseError::Invalid(
            "video and audio clips need distinct tracks".to_string(),
        ));
    }
    let at = parse_at(f, d)?;
    let video = parse_segment(f, "video")?;
    let audio = parse_segment(f, "audio")?;
    f.finish(ADD_USAGE)?;
    Ok(Action::AddLinked {
        track,
        audio_track,
        at,
        video,
        audio,
    })
}

fn parse_segment(f: &mut Flags, name: &str) -> Result<Segment, ParseError> {
    let raw = f
        .take(name)
        .ok_or_else(|| ParseError::Invalid(format!("--{name} JSON is required — {ADD_USAGE}")))?;
    serde_json::from_str(&raw)
        .map_err(|e| ParseError::Invalid(format!("--{name} is not a valid segment JSON: {e}")))
}

const LINK_USAGE: &str = ":link CLIP CLIP… | :link --clip N --clip N";

/// Parse `:link …`: two or more clip ids (positional, comma-separated, or
/// repeated `--clip`).
pub(super) fn link(f: &mut Flags) -> Result<Action, ParseError> {
    let mut clips = Vec::new();
    for raw in f.take_all("clip") {
        for part in raw.split(',') {
            clips.push(parse_clip(part.trim(), "--clip")?);
        }
    }
    if let Some(raw) = f.take("clips") {
        for part in raw.split(',') {
            clips.push(parse_clip(part.trim(), "--clips")?);
        }
    }
    for raw in f.positionals() {
        for part in raw.split(',') {
            clips.push(parse_clip(part.trim(), "clip")?);
        }
    }
    if clips.len() < 2 {
        return Err(ParseError::Invalid(format!(
            "linking needs two or more clips — {LINK_USAGE}"
        )));
    }
    f.finish(LINK_USAGE)?;
    Ok(Action::Link { clips })
}

fn parse_clip(raw: &str, what: &str) -> Result<u32, ParseError> {
    let id: u32 = raw
        .parse()
        .map_err(|_| ParseError::Invalid(format!("{what} expects a clip id, got {raw:?}")))?;
    crate::project::SegmentId::new(id)
        .map(crate::project::SegmentId::get)
        .map_err(|e| ParseError::Invalid(format!("{what}: {e}")))
}

/// Parse `:unlink [--clip N]` (defaults to the clip under the playhead).
pub(super) fn unlink(f: &mut Flags, d: &ParseDefaults) -> Result<Action, ParseError> {
    let positional = f.positional();
    let flagged = opt_segment_id(f, "clip")?;
    if positional.is_some() && flagged.is_some() {
        return Err(ParseError::Invalid(
            "unlink: use CLIP or --clip N, not both".to_string(),
        ));
    }
    let clip = match positional {
        Some(raw) => Some(parse_clip(&raw, "clip")?),
        None => match flagged {
            Some(id) => Some(id.get()),
            None => default_segment_id(d.clip)?.map(crate::project::SegmentId::get),
        },
    }
    .ok_or_else(|| ParseError::Invalid("unlink addresses a clip — pass --clip N".to_string()))?;
    f.finish(":unlink [--clip N]")?;
    Ok(Action::Unlink { clip })
}
