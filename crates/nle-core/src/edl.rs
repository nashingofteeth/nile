//! CMX3600 EDL parsing — pure, no processes.
//!
//! An EDL is a text list of events (`NNN  REEL  TRK  TRANS  SRC_IN SRC_OUT
//! REC_IN REC_OUT`) plus `TITLE:` / `FCM:` headers and `*` comment lines
//! (which usually carry `FROM CLIP NAME:` / `SOURCE FILE:` — the best
//! asset-matching hints). Cuts only: a non-cut event (`D`, `W001`, `K`, …) is
//! imported as a cut and reported in [`EdlDoc::warnings`] — a transition is
//! never silently invented, and the transition field is otherwise ignored.

use thiserror::Error;

use crate::time::{Seconds, Timecode, frames_to_seconds, parse_timecode, timecode_to_frames};
use crate::timeline::{Clip, Gap, Segment, Timeline, Track, TrackKind};

/// Why an EDL could not be parsed.
#[derive(Debug, Error, PartialEq)]
pub enum EdlError {
    /// The text held no event lines.
    #[error("no events found in the EDL")]
    NoEvents,
    /// An event line did not match the CMX3600 grammar.
    #[error("event {event}: malformed line: {line:?}")]
    Malformed {
        /// 1-based index among kept events (zero-length events are skipped
        /// before numbering).
        event: usize,
        /// The offending line.
        line: String,
    },
    /// A timecode field could not be parsed.
    #[error("event {event}: bad timecode {value:?}")]
    Timecode {
        /// 1-based index among kept events (zero-length events are skipped
        /// before numbering).
        event: usize,
        /// The offending timecode text.
        value: String,
    },
}

/// One EDL event.
#[derive(Debug, Clone, PartialEq)]
pub struct EdlEvent {
    /// Event number as written.
    pub num: u32,
    /// Reel / tape name (e.g. `AX`, `BL`, or a filename in file-based EDLs).
    pub reel: String,
    /// Channel: `V`, `A`, `A2`, `B`, `AA`, …
    pub channel: String,
    /// Transition token as written (`C`, `D`, `W001`, `K`, …). Only `C` is a
    /// real cut; anything else is imported as one and warned about.
    pub transition: String,
    /// Source in-point.
    pub src_in: Timecode,
    /// Source out-point.
    pub src_out: Timecode,
    /// Record (timeline) in-point.
    pub rec_in: Timecode,
    /// Record (timeline) out-point.
    pub rec_out: Timecode,
    /// `* FROM CLIP NAME:` when present.
    pub clip_name: Option<String>,
    /// `* SOURCE FILE:` when present.
    pub source_file: Option<String>,
}

/// A parsed EDL.
#[derive(Debug, Clone, PartialEq)]
pub struct EdlDoc {
    /// `TITLE:` header, if present.
    pub title: Option<String>,
    /// Whether the header declared drop-frame timecode (`FCM: DROP FRAME`).
    pub drop_frame: bool,
    /// The events, in file order.
    pub events: Vec<EdlEvent>,
    /// Non-fatal notes: a non-cut event imported as a cut, etc.
    pub warnings: Vec<String>,
}

/// Parse CMX3600 text into an `EdlDoc`.
pub fn parse(input: &str) -> Result<EdlDoc, EdlError> {
    let mut title = None;
    let mut drop_frame = false;
    let mut events: Vec<EdlEvent> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("TITLE:") {
            title = Some(rest.trim().to_string());
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix("FCM:") {
            let up = rest.trim().to_uppercase();
            drop_frame = up.contains("DROP") && !up.contains("NON");
            continue;
        }
        if let Some(rest) = trimmed.strip_prefix('*') {
            // Comment lines attach to the most recent event.
            if let Some(ev) = events.last_mut() {
                let rest = rest.trim();
                if let Some(v) = rest.strip_prefix("FROM CLIP NAME:") {
                    ev.clip_name = Some(v.trim().to_string());
                } else if let Some(v) = rest.strip_prefix("SOURCE FILE:") {
                    ev.source_file = Some(v.trim().to_string());
                }
            }
            continue;
        }
        // An event starts with its event number.
        if !trimmed.as_bytes()[0].is_ascii_digit() {
            continue;
        }
        let ev = parse_event(trimmed, events.len() + 1)?;
        // A zero-length event contributes nothing — a marker line, or the
        // outgoing half of a dissolve some writers emit. Drop it rather than
        // sinking the import; a *negative* span is still an error (`build`).
        // A black event is the exception for its source side: there is
        // nothing to read, so its source span is legitimately zero, and the
        // record span is the black's length (`build` makes a gap of it).
        // Dropping zero-source black loses head/tail black and shifts every
        // later event off record time.
        if ev.rec_out == ev.rec_in || (ev.src_out == ev.src_in && !is_black_reel(&ev.reel)) {
            warnings.push(format!("event {}: zero-length event skipped", ev.num));
            continue;
        }
        // Cuts only: a dissolve/wipe/key is imported as a cut rather than
        // sinking the whole list — real conform EDLs are full of them.
        if !ev.transition.eq_ignore_ascii_case("C") {
            warnings.push(format!(
                "event {}: transition {:?} imported as a cut (transitions are not imported)",
                ev.num, ev.transition
            ));
        }
        events.push(ev);
    }

    if events.is_empty() {
        return Err(EdlError::NoEvents);
    }
    Ok(EdlDoc {
        title,
        drop_frame,
        events,
        warnings,
    })
}

/// Parse one event line. The last four whitespace-separated tokens are the
/// timecodes; token 4 is the transition, token 5 (when present, between the
/// transition and the timecodes) is the transition duration.
fn parse_event(line: &str, event: usize) -> Result<EdlEvent, EdlError> {
    let tokens: Vec<&str> = line.split_whitespace().collect();
    let bad = || EdlError::Malformed {
        event,
        line: line.to_string(),
    };
    if tokens.len() < 8 {
        return Err(bad());
    }
    let num: u32 = tokens[0].parse().map_err(|_| bad())?;
    let reel = tokens[1].to_string();
    let channel = tokens[2].to_string();
    let transition = tokens[3].to_string();
    let tc = |i: usize| -> Result<Timecode, EdlError> {
        let v = tokens[tokens.len() - 4 + i];
        parse_timecode(v).map_err(|_| EdlError::Timecode {
            event,
            value: v.to_string(),
        })
    };
    Ok(EdlEvent {
        num,
        reel,
        channel,
        transition,
        src_in: tc(0)?,
        src_out: tc(1)?,
        rec_in: tc(2)?,
        rec_out: tc(3)?,
        clip_name: None,
        source_file: None,
    })
}

/// Resolve a reel/clip name to an asset id (the caller owns the pool).
pub type ReelMap<'a> = dyn Fn(&EdlEvent) -> Option<u32> + 'a;

/// Why an EDL could not be turned into a timeline.
#[derive(Debug, Error, PartialEq)]
pub enum BuildError {
    /// The parsed EDL had no events.
    #[error("the EDL has no events")]
    Empty,
    /// The channel token is not recognised.
    #[error(
        "event {event}: unknown channel {channel:?} (expected V, A, A2, AA, B, or a slash combination)"
    )]
    UnknownChannel {
        /// Event number.
        event: u32,
        /// The channel token as written.
        channel: String,
    },
    /// Two events claim overlapping record time.
    #[error("event {event}: overlapping record time (cuts only)")]
    Overlap {
        /// Event number.
        event: u32,
    },
    /// The source out-point is not after the in-point.
    #[error("event {event}: source out is not after source in")]
    BadSpan {
        /// Event number.
        event: u32,
    },
    /// The record out-point is not after the in-point.
    #[error("event {event}: record out is not after record in")]
    RecSpan {
        /// Event number.
        event: u32,
    },
    /// The span cannot be represented at the project frame rate.
    #[error("event {event}: span is too long to represent at this frame rate")]
    TooLong {
        /// Event number.
        event: u32,
    },
    /// No pooled asset matched the event's reel/name.
    #[error("event {event}: no pool asset matches {name:?}")]
    Unresolved {
        /// Event number.
        event: u32,
        /// The name that could not be resolved.
        name: String,
    },
}

fn hint(ev: &EdlEvent) -> Option<String> {
    ev.source_file.clone().or_else(|| ev.clip_name.clone())
}

/// Does a channel code designate video (or audio)? Codes combine with `/`
/// (`AA/V` = both audio channels *plus* video), so match any part — a plain
/// `starts_with('V')` reads `AA/V` as audio-only and loses the picture.
pub fn channel_has(channel: &str, kind: char) -> bool {
    channel
        .split('/')
        .any(|part| part.trim().to_ascii_uppercase().starts_with(kind))
}

/// Is this reel a black / empty-space reel? Standard EDLs write `BL`; some
/// systems use `BLK` or `BLACK`. An event on one is a gap, not a clip.
pub fn is_black_reel(reel: &str) -> bool {
    matches!(
        reel.trim().to_ascii_uppercase().as_str(),
        "BL" | "BLK" | "BLACK"
    )
}

/// Is this channel code entirely known? Parts combine with `/`, and each
/// must name video (`V…`), audio (`A…`) or both audio channels (`B`). An
/// unknown part is a hard error in [`build`] — dropping the event silently
/// would make the rest of the record timeline look right while one event
/// vanished.
fn valid_channel(channel: &str) -> bool {
    channel.split('/').all(|part| {
        let part = part.trim().to_ascii_uppercase();
        !part.is_empty() && (part == "B" || part.starts_with('A') || part.starts_with('V'))
    })
}

/// The audio channel a code names (`AA/V` → `AA`, `A2/V` → `A2`, `B` → `AA`),
/// or `None` when it names no audio. The parts are the grouping key, so
/// `AA/V` and `AA` land on the same track; `B` is CMX for both audio
/// channels, so it groups with `AA` instead of inventing a third channel.
fn audio_channel(channel: &str) -> Option<String> {
    let parts: Vec<String> = channel
        .split('/')
        .map(|p| p.trim().to_ascii_uppercase())
        .filter_map(|p| match p.as_str() {
            "B" => Some("AA".to_string()),
            _ if p.starts_with('A') => Some(p),
            _ => None,
        })
        .collect();
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn frames_of(tc: Timecode, doc: &EdlDoc, fps: Seconds) -> Option<i64> {
    timecode_to_frames(tc, fps, doc.drop_frame)
}

/// Build a timeline from `doc`: video events become video track 0, then one
/// audio track per distinct audio channel. A document with no video events is
/// audio-only — the model requires a video track, so track 0 is still present
/// but empty (no invented picture), and the timeline's length comes from the
/// audio tracks. Record-position gaps become `Gap` segments; source
/// timecodes map to file time by subtracting `src_offset_frames`. A clip
/// plays at `source_span / record_span` — for a plain 1× edit that is exactly
/// `1`, and when an EDL came out of an edit with a speed change the ratio
/// recovers it (so the built timeline still matches the record times instead
/// of drifting after the event). Audio events whose reel + source range match
/// a video event are *linked* (the video clip already carries that audio) and
/// are skipped, so linked a/v doesn't double.
pub fn build(
    doc: &EdlDoc,
    fps: Seconds,
    src_offset_frames: i64,
    resolve: &ReelMap,
) -> Result<Timeline, BuildError> {
    // An event's channel must name picture or sound. Refuse an unknown code
    // instead of dropping the event: a missing event shifts every later cut
    // off record time, which looks like a conform bug rather than bad input.
    if doc.events.is_empty() {
        return Err(BuildError::Empty);
    }
    for ev in &doc.events {
        if !valid_channel(&ev.channel) {
            return Err(BuildError::UnknownChannel {
                event: ev.num,
                channel: ev.channel.clone(),
            });
        }
    }
    let mut video: Vec<&EdlEvent> = doc
        .events
        .iter()
        .filter(|e| channel_has(&e.channel, 'V'))
        .collect();
    video.sort_by_key(|e| frames_of(e.rec_in, doc, fps).unwrap_or(i64::MAX));

    let mut next_id = 1u32;
    // Standard EDLs start record time at 01:00:00:00 — the earliest event
    // is the timeline origin, not zero. An unrepresentable frame is skipped
    // here; `track_of` below refuses its event with a typed error.
    let rec_origin = doc
        .events
        .iter()
        .filter_map(|e| frames_of(e.rec_in, doc, fps))
        .min()
        .unwrap_or(0);
    // A timecode's frame count can outrun `Ratio<i64>` at an accepted extreme
    // rate; refuse that event by number instead of panicking in the division.
    let span = |frames: i64, event: u32| {
        frames_to_seconds(frames, fps).ok_or(BuildError::TooLong { event })
    };
    let mut track_of =
        |events: &[&EdlEvent], overlap_ok: bool| -> Result<Vec<Segment>, BuildError> {
            let mut segs = Vec::new();
            let mut cursor = rec_origin;
            for ev in events {
                let too_long = || BuildError::TooLong { event: ev.num };
                let rec_in = frames_of(ev.rec_in, doc, fps).ok_or_else(too_long)?;
                let rec_out = frames_of(ev.rec_out, doc, fps).ok_or_else(too_long)?;
                if rec_in < cursor {
                    if overlap_ok {
                        continue;
                    }
                    return Err(BuildError::Overlap { event: ev.num });
                }
                if rec_in > cursor {
                    segs.push(Segment::Gap(Gap {
                        duration: span(rec_in - cursor, ev.num)?,
                    }));
                }
                let src_in = frames_of(ev.src_in, doc, fps)
                    .and_then(|frames| frames.checked_sub(src_offset_frames))
                    .ok_or_else(too_long)?;
                let src_out = frames_of(ev.src_out, doc, fps)
                    .and_then(|frames| frames.checked_sub(src_offset_frames))
                    .ok_or_else(too_long)?;
                // nile's timeline span for a clip is source / speed, and the
                // record span is the timeline span the original edit used —
                // so their ratio IS the speed. Equal spans reduce to 1.
                // (A black event's record span is the gap's length; parse
                // already dropped a zero-length one.)
                if rec_out <= rec_in {
                    return Err(BuildError::RecSpan { event: ev.num });
                }
                match resolve(ev) {
                    Some(asset) => {
                        // A clip must have material; black legitimately has
                        // none (its source span is zero).
                        if src_out <= src_in {
                            return Err(BuildError::BadSpan { event: ev.num });
                        }
                        let speed = Seconds::new(src_out - src_in, rec_out - rec_in);
                        segs.push(Segment::Clip(Clip {
                            id: next_id,
                            asset,
                            asset_in: span(src_in, ev.num)?,
                            asset_out: span(src_out, ev.num)?,
                            speed,
                            effects: Vec::new(),
                        }));
                        next_id += 1;
                    }
                    // A black event (`BL`) is empty space, not a clip — the
                    // fuzzy reel matcher used to latch it onto `blue.mp4`.
                    None if is_black_reel(&ev.reel) => segs.push(Segment::Gap(Gap {
                        duration: span(rec_out - rec_in, ev.num)?,
                    })),
                    None => {
                        return Err(BuildError::Unresolved {
                            event: ev.num,
                            name: hint(ev).unwrap_or_else(|| ev.reel.clone()),
                        });
                    }
                }
                cursor = rec_out;
            }
            Ok(segs)
        };

    let video_segs = track_of(&video, false)?;
    let mut tracks = vec![Track::with_segments(TrackKind::Video, video_segs)];

    // Linked-audio keys: (reel, src_in_frames, src_out_frames). `track_of`
    // above already refused an unrepresentable source frame, so these are
    // `Some`; the sentinel keeps this infallible map panic-free anyway.
    let linked: Vec<(String, i64, i64)> = video
        .iter()
        .map(|e| {
            (
                e.reel.clone(),
                frames_of(e.src_in, doc, fps).unwrap_or(i64::MAX),
                frames_of(e.src_out, doc, fps).unwrap_or(i64::MAX),
            )
        })
        .collect();

    let mut channels: Vec<String> = doc
        .events
        .iter()
        .filter_map(|e| audio_channel(&e.channel))
        .collect();
    channels.sort();
    channels.dedup();

    for ch in channels {
        let evs: Vec<&EdlEvent> = doc
            .events
            .iter()
            .filter(|e| {
                audio_channel(&e.channel).as_deref() == Some(ch.as_str())
                    && !linked.contains(&(
                        e.reel.clone(),
                        frames_of(e.src_in, doc, fps).unwrap_or(i64::MAX),
                        frames_of(e.src_out, doc, fps).unwrap_or(i64::MAX),
                    ))
            })
            .collect();
        let mut evs = evs;
        evs.sort_by_key(|e| frames_of(e.rec_in, doc, fps).unwrap_or(i64::MAX));
        if evs.is_empty() {
            continue;
        }
        let segs = track_of(&evs, true)?;
        if !segs.is_empty() {
            tracks.push(Track::with_segments(TrackKind::Audio, segs));
        }
    }

    Ok(Timeline { tracks })
}

#[cfg(test)]
mod tests {
    use super::*;

    const CUT_EDL: &str = "\
TITLE: Demo
FCM: NON-DROP FRAME

001  AX       V     C        00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
* FROM CLIP NAME: red.mp4
002  AX       V     C        00:00:01:00 00:00:03:00 01:00:02:00 01:00:04:00
* SOURCE FILE: /media/blue.mp4
";

    #[test]
    fn parses_cuts_and_comments() {
        let doc = parse(CUT_EDL).unwrap();
        assert_eq!(doc.title.as_deref(), Some("Demo"));
        assert!(!doc.drop_frame);
        assert_eq!(doc.events.len(), 2);
        let e = &doc.events[0];
        assert_eq!(e.num, 1);
        assert_eq!(e.reel, "AX");
        assert_eq!(e.channel, "V");
        assert_eq!(e.transition, "C");
        assert_eq!(e.src_in, parse_timecode("00:00:00:00").unwrap());
        assert_eq!(e.rec_out, parse_timecode("01:00:02:00").unwrap());
        assert_eq!(e.clip_name.as_deref(), Some("red.mp4"));
        assert_eq!(
            doc.events[1].source_file.as_deref(),
            Some("/media/blue.mp4")
        );
    }

    #[test]
    fn detects_drop_frame() {
        let doc = parse(
            "FCM: DROP FRAME\n\n001 AX V C 00:00:00;00 00:00:01;00 01:00:00;00 01:00:01;00\n",
        )
        .unwrap();
        assert!(doc.drop_frame);
        assert_eq!(doc.events.len(), 1);
    }

    // Cuts only: a dissolve, a wipe and a key are each imported as a cut and
    // reported — a real conform EDL is full of them, and sinking the whole
    // list on one is the wrong trade.
    #[test]
    fn non_cut_events_become_cuts() {
        let edl = "\
001  AX  V  D  024  00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002  AX  V  W001 012  00:00:00:00 00:00:02:00 01:00:02:00 01:00:04:00
003  AX  V  K        00:00:00:00 00:00:02:00 01:00:04:00 01:00:06:00
";
        let doc = parse(edl).unwrap();
        assert_eq!(doc.events.len(), 3);
        assert_eq!(doc.events[0].transition, "D");
        assert_eq!(doc.events[1].transition, "W001");
        assert_eq!(doc.events[2].transition, "K");
        assert_eq!(doc.warnings.len(), 3, "{:?}", doc.warnings);
        assert!(
            doc.warnings[0].contains("imported as a cut"),
            "{}",
            doc.warnings[0]
        );
    }

    // A zero-length event (a marker line, or the outgoing half of a dissolve
    // some writers emit) is dropped with a warning, not a fatal error.
    #[test]
    fn a_zero_length_event_is_skipped() {
        let edl = "\
001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 AX V C 00:00:00:00 00:00:00:00 01:00:02:00 01:00:02:00
003 AX V C 00:00:00:00 00:00:02:00 01:00:02:00 01:00:04:00
";
        let doc = parse(edl).unwrap();
        assert_eq!(doc.events.len(), 2, "the marker is dropped");
        assert_eq!(doc.warnings.len(), 1, "{:?}", doc.warnings);
        assert!(
            doc.warnings[0].contains("zero-length"),
            "{}",
            doc.warnings[0]
        );
        // The timeline is the two real events, adjacent.
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks[0].segments.len(), 2);
    }

    // A black event (`BL`) is empty space, not a clip.
    #[test]
    fn a_black_reel_becomes_a_gap() {
        let edl = "\
001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 BL V C 00:00:00:00 00:00:01:00 01:00:02:00 01:00:03:00
003 AX V C 00:00:00:00 00:00:02:00 01:00:03:00 01:00:05:00
";
        let doc = parse(edl).unwrap();
        // The resolver knows only `AX`; `BL` is black, not unresolved.
        let resolve = |ev: &EdlEvent| (ev.reel == "AX").then_some(1);
        let tl = build(&doc, Seconds::from_integer(30), 0, &resolve).unwrap();
        match &tl.tracks[0].segments[..] {
            [Segment::Clip(_), Segment::Gap(g), Segment::Clip(_)] => {
                assert_eq!(g.duration, Seconds::from_integer(1), "the black span");
            }
            other => panic!("expected clip, gap, clip, got {other:?}"),
        }
    }

    // A zero-source black is kept: its source is legitimately empty, its
    // record span is the black's length. Dropping it used to erase head/tail
    // black and shift every later event off record time (the timeline
    // started at the first *kept* event).
    #[test]
    fn black_with_a_zero_source_is_kept_as_a_gap() {
        let edl = "\
001 BL V C 00:00:00:00 00:00:00:00 01:00:00:00 01:00:02:00
002 AX V C 00:00:00:00 00:00:02:00 01:00:02:00 01:00:04:00
";
        let doc = parse(edl);
        assert!(doc.is_ok(), "{:?}", doc.err());
        let doc = doc.unwrap();
        assert_eq!(doc.events.len(), 2, "no zero-length skip");
        assert!(doc.warnings.is_empty(), "{:?}", doc.warnings);
        let resolve = |ev: &EdlEvent| (ev.reel == "AX").then_some(1);
        let tl = build(&doc, Seconds::from_integer(30), 0, &resolve).unwrap();
        match &tl.tracks[0].segments[..] {
            [Segment::Gap(g), Segment::Clip(_)] => {
                assert_eq!(g.duration, Seconds::from_integer(2), "the head black");
            }
            other => panic!("expected gap, clip, got {other:?}"),
        }
    }

    #[test]
    fn rejects_empty_and_malformed() {
        assert_eq!(parse("TITLE: x\n"), Err(EdlError::NoEvents));
        assert!(matches!(
            parse("001 AX V C\n"),
            Err(EdlError::Malformed { event: 1, .. })
        ));
        assert!(matches!(
            parse("001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 nope\n"),
            Err(EdlError::Timecode { event: 1, .. })
        ));
    }

    fn some_asset(_: &EdlEvent) -> Option<u32> {
        Some(7)
    }

    #[test]
    fn timeline_origin_is_the_earliest_record_event() {
        let edl = "001 AX V C 00:00:00:00 00:00:02:00 01:00:05:00 01:00:07:00\n";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        let segs = &tl.tracks[0].segments;
        assert_eq!(segs.len(), 1, "{segs:?}");
        assert!(matches!(segs[0], Segment::Clip(_)), "{segs:?}");
        assert_eq!(
            tl.end(),
            Seconds::from_integer(2),
            "origin is the earliest event, not 01:00:00:00"
        );
    }

    #[test]
    fn builds_video_with_record_gaps() {
        // Event 2 starts one second late → a record gap between them.
        let edl = "\
001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 AX V C 00:00:01:00 00:00:03:00 01:00:03:00 01:00:05:00
";
        let doc = parse(edl).unwrap();
        let fps = Seconds::from_integer(30);
        let tl = build(&doc, fps, 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 1);
        let segs = &tl.tracks[0].segments;
        assert!(matches!(segs[0], Segment::Clip(_)), "{segs:?}");
        assert!(matches!(&segs[1], Segment::Gap(g) if g.duration == Seconds::from_integer(1)));
        assert!(matches!(segs[2], Segment::Clip(_)), "{segs:?}");
    }

    #[test]
    fn an_unrepresentable_span_at_an_extreme_rate_is_refused() {
        let fps = Seconds::new(i64::MAX, 86400);
        // A clip's source span: one second of timecode rounds to a frame
        // count whose seconds overflow i64 at this rate.
        let clip = "001 AX V C 00:00:00:00 00:00:01:00 01:00:00:00 01:00:01:00\n";
        let doc = parse(clip).unwrap();
        let err = build(&doc, fps, 0, &some_asset).unwrap_err();
        assert_eq!(err, BuildError::TooLong { event: 1 });

        // A black gap reaches the same conversion through the record span.
        let black = "001 BL V C 00:00:00:00 00:00:00:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(black).unwrap();
        let resolve = |ev: &EdlEvent| (ev.reel == "AX").then_some(1);
        let err = build(&doc, fps, 0, &resolve).unwrap_err();
        assert_eq!(err, BuildError::TooLong { event: 1 });
    }

    #[test]
    fn speed_conform_matches_record_layout() {
        // 4s of source over an 8s record span = 0.5x: the built clip occupies
        // the full record span, so the timeline layout matches the record
        // times (the old fixed-1x build drifted every event after it by 4s).
        let edl = "\
001 AX V C 00:00:00:00 00:00:04:00 01:00:00:00 01:00:08:00
002 AX V C 00:00:04:00 00:00:06:00 01:00:08:00 01:00:10:00
";
        let doc = parse(edl).unwrap();
        let fps = Seconds::from_integer(30);
        let tl = build(&doc, fps, 0, &some_asset).unwrap();
        let segs = &tl.tracks[0].segments;
        match &segs[0] {
            Segment::Clip(c) => {
                assert_eq!(c.speed, Seconds::new(1, 2));
                assert_eq!(c.duration(), Seconds::from_integer(8));
            }
            _ => panic!("expected a clip"),
        }
        // No gap: event 2 starts exactly where the slowed event 1 ends.
        match (&segs[0], &segs[1]) {
            (Segment::Clip(a), Segment::Clip(b)) => assert_eq!(b.asset_in, a.asset_out),
            _ => panic!("expected two clips"),
        }
        assert_eq!(tl.end(), Seconds::from_integer(10));
    }

    #[test]
    fn a_one_frame_conform_reduces_to_one_x() {
        // 60 frames of source over 60 frames of record → 1/1, not 60/60.
        let edl = "001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        match &tl.tracks[0].segments[0] {
            Segment::Clip(c) => assert_eq!(c.speed, Seconds::from_integer(1)),
            _ => panic!("expected a clip"),
        }
    }

    #[test]
    fn rejects_a_non_positive_record_span() {
        let edl = "001 AX V C 00:00:00:00 00:00:02:00 01:00:02:00 01:00:00:00\n";
        let doc = parse(edl).unwrap();
        let err = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap_err();
        assert!(matches!(err, BuildError::RecSpan { event: 1 }), "{err:?}");
    }

    #[test]
    fn source_offset_maps_to_file_time() {
        let edl = "001 AX V C 01:00:00:00 01:00:02:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(edl).unwrap();
        let fps = Seconds::from_integer(30);
        let off = timecode_to_frames(parse_timecode("01:00:00:00").unwrap(), fps, false)
            .expect("one hour at 30 fps fits");
        let tl = build(&doc, fps, off, &some_asset).unwrap();
        match &tl.tracks[0].segments[0] {
            Segment::Clip(c) => {
                assert_eq!(c.asset_in, Seconds::from_integer(0));
                assert_eq!(c.asset_out, Seconds::from_integer(2));
            }
            _ => panic!("expected a clip"),
        }
    }

    #[test]
    fn unresolved_event_errors() {
        let edl = "001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(edl).unwrap();
        let none = |_: &EdlEvent| None;
        let err = build(&doc, Seconds::from_integer(30), 0, &none).unwrap_err();
        assert!(
            matches!(err, BuildError::Unresolved { event: 1, .. }),
            "{err:?}"
        );
    }

    // A combined channel code (`AA/V`) carries both picture and sound: a
    // plain `starts_with('V')` read it as audio-only and the build failed
    // with "no video events". The video clip carries the embedded audio, so
    // the audio side is linked (no second track), not doubled.
    #[test]
    fn a_combined_channel_code_counts_as_video() {
        let edl = "001 AX AA/V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 1, "the video clip carries the sound");
        assert_eq!(tl.tracks[0].kind, TrackKind::Video);
        assert_eq!(tl.tracks[0].segments.len(), 1);

        // A distinct audio event still gets its own track.
        let edl = "\
001 AX AA/V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 MU A   C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 2, "video + the distinct audio");
    }

    #[test]
    fn linked_audio_is_skipped_but_distinct_audio_gets_a_track() {
        let edl = "\
001 AX V C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 AX A C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
003 MU A C 00:00:00:00 00:00:05:00 01:00:00:00 01:00:05:00
";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 2, "video + one distinct audio track");
        assert_eq!(tl.tracks[0].kind, TrackKind::Video);
        assert_eq!(tl.tracks[1].kind, TrackKind::Audio);
        // The linked A event (same reel + src as the video) is skipped;
        // only the MU event remains.
        assert_eq!(tl.tracks[1].segments.len(), 1);
    }

    // An audio-only EDL has no picture to invent: the base video track is
    // present (the model requires one) but empty, and the record layout lives
    // on the audio track. Timeline length comes from the audio, not from 0.
    #[test]
    fn an_audio_only_edl_builds_an_empty_video_track() {
        let edl = "\
001 MU A C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00
002 MU A C 00:00:02:00 00:00:03:00 01:00:03:00 01:00:04:00
";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 2, "empty video + audio");
        assert_eq!(tl.tracks[0].kind, TrackKind::Video);
        assert!(tl.tracks[0].segments.is_empty(), "no invented picture");
        assert_eq!(tl.tracks[1].kind, TrackKind::Audio);
        // Event 2 starts one second late: clip, gap, clip on the audio track.
        assert_eq!(tl.tracks[1].segments.len(), 3);
        assert!(matches!(
            &tl.tracks[1].segments[1],
            Segment::Gap(g) if g.duration == Seconds::from_integer(1)
        ));
        assert_eq!(tl.end(), Seconds::from_integer(4), "record time wins");
        tl.validate().expect("a video track may be empty");
    }

    // CMX `B` is both audio channels, so it is audio (grouped like `AA`), not
    // an unknown code and not picture.
    #[test]
    fn a_b_channel_is_audio_not_an_unknown() {
        let edl = "001 MU B C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n";
        let doc = parse(edl).unwrap();
        let tl = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap();
        assert_eq!(tl.tracks.len(), 2);
        assert!(tl.tracks[0].segments.is_empty());
        assert_eq!(tl.tracks[1].kind, TrackKind::Audio);
        assert_eq!(tl.tracks[1].segments.len(), 1);
    }

    // An empty document has nothing to build; an empty project is not an
    // import. (A document with only audio events is valid, see above.)
    #[test]
    fn an_empty_edl_is_refused() {
        let doc = EdlDoc {
            title: None,
            drop_frame: false,
            events: Vec::new(),
            warnings: Vec::new(),
        };
        let err = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap_err();
        assert_eq!(err, BuildError::Empty);
    }

    // An unknown channel is refused by name; dropping it would delete an
    // event and shift the rest of the record timeline.
    #[test]
    fn an_unknown_channel_is_refused() {
        for channel in ["X", "V/X", "N"] {
            let edl =
                format!("001 MU {channel} C 00:00:00:00 00:00:02:00 01:00:00:00 01:00:02:00\n");
            let doc = parse(&edl).unwrap();
            let err = build(&doc, Seconds::from_integer(30), 0, &some_asset).unwrap_err();
            assert!(
                matches!(&err, BuildError::UnknownChannel { event: 1, channel: c } if c == channel),
                "{channel}: {err:?}"
            );
        }
    }
}
