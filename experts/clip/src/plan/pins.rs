//! Pinned per-case camera corrections.
//!
//! `clipgen corrections` turns notes into hard source-time pins (camera /
//! "avoid cam N") or window trims (start/end cues). `plan --corrections`
//! trims the candidate and overlays the pins after the judge/backstops, so a
//! human note survives a re-plan and the re-render. Notes that resolve to no
//! correction stay visible as unresolved instead of being guessed.
//!
//! Camera pins, avoid-cam, source-window trims, cut-offs and crop nudges are
//! deterministic; a crop anchor pins the measured subject x at its note time
//! when a subject-box product is supplied.

use std::path::Path;

use nle_core::timeline::{Segment, TrackKind};
use nle_core::{Project, Word, secs_f64};
use nle_expert_kit::{Case, CaseState};
use serde::{Deserialize, Serialize};

use super::speakers::Side;
use crate::candidate::Candidate;
use crate::error::Error;
use crate::transcript::sentences_from_words;

/// How long a "briefly cut to cam N here" note holds before returning.
const BRIEF_CUTAWAY: f64 = 2.0;

/// Whether a correction written for `sequence` applies while planning the
/// active source sequence.
///
/// Notes are authored on the delivered (derived) sequence, while a re-plan
/// derives from the root source sequence, so a derived sequence whose origin
/// chain reaches the active sequence shares the same show clock and applies.
pub(crate) fn sequence_applies(
    project: &Project,
    active: Option<u32>,
    sequence: Option<u32>,
) -> bool {
    let Some(id) = sequence else {
        return true;
    };
    if Some(id) == active {
        return true;
    }
    let Some(active) = active else {
        return false;
    };
    let mut current = project.sequence(id);
    for _ in 0..16 {
        let Some(sequence) = current else {
            return false;
        };
        match &sequence.origin {
            nle_core::SequenceOrigin::Root => return false,
            nle_core::SequenceOrigin::Derived { from, .. } if *from == active => return true,
            nle_core::SequenceOrigin::Derived { from, .. } => {
                current = project.sequence(*from);
            }
        }
    }
    false
}

/// One hard camera pin in source seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// Source start (inclusive).
    pub start: f64,
    /// Source end (exclusive).
    pub end: f64,
    /// Camera number.
    pub cam: u32,
    /// Optional crop side for this shot (e.g. "cropped to left side person").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_side: Option<Side>,
    /// Sequence the pin belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the pin, for provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// One "avoid cam N" rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Avoid {
    /// Camera number to stay off.
    pub cam: u32,
    /// Sequence the rule belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A source-window trim from a timing note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// New source start, when a note moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// New source end, when a note moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Sequence the window belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A cut-off line: extend the clip to the end of the spoken word at `at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cutoff {
    /// Source time of the flag.
    pub at: f64,
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// Sequence the cutoff belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the cutoff.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A deterministic crop nudge from a crop note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropAdjust {
    /// Scale of the crop window (1.0 is unchanged, 0.9 tighter).
    pub scale: f64,
    /// Horizontal shift as a fraction of the source width.
    pub shift_x: f64,
    /// Sequence the nudge belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the nudge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A measured crop anchor: pin the crop to the subject at `at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropAnchor {
    /// Source time of the note.
    pub at: f64,
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// Sequence the anchor belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the anchor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// The `corrections.json` document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Corrections {
    /// Sequence of the last write; `None` was global. Entries carry their own
    /// sequence, so a merged file can hold several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Camera pins, sorted by start.
    #[serde(default)]
    pub pins: Vec<Pin>,
    /// Cameras a note asked to stay off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<Avoid>,
    /// Source-window trims, one per sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<Window>,
    /// Cut-off lines to extend from the phrase end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutoffs: Vec<Cutoff>,
    /// Crop nudges, one per sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crops: Vec<CropAdjust>,
    /// Crop anchors measured from the subject boxes at a note time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_anchors: Vec<CropAnchor>,
    /// Note categories/ids with no deterministic correction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<String>,
}

/// Read `corrections.json`.
pub fn read_corrections(path: &Path) -> Result<Corrections, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

struct Note<'a> {
    id: &'a str,
    category: &'a str,
    text: String,
    time_ms: f64,
    clock: &'a str,
}

fn notes(cases: &[Case], sequence: Option<u32>) -> Vec<Note<'_>> {
    cases
        .iter()
        .filter(|case| case.state != CaseState::Dismissed)
        .filter(|case| {
            case.data.get("source").and_then(|value| value.as_str()) == Some("annotation")
        })
        .filter(|case| case.data.get("retired") != Some(&serde_json::Value::Bool(true)))
        .filter(|case| {
            sequence.is_none_or(|sequence| {
                case.data.get("sequence").and_then(|value| value.as_u64()) == Some(sequence as u64)
            })
        })
        .filter_map(|case| {
            Some(Note {
                id: &case.id,
                category: case.data.get("category")?.as_str()?,
                text: case.data.get("text")?.as_str()?.to_ascii_lowercase(),
                time_ms: case.data.get("time_ms")?.as_f64()?,
                clock: case.data.get("clock")?.as_str()?,
            })
        })
        .collect()
}

/// Camera numbers named in a note (`cam 2`, `camera#3`), deduplicated.
fn named_cams(text: &str) -> Vec<u32> {
    let mut cams = Vec::new();
    let mut rest = text;
    while let Some(index) = rest.find("cam") {
        let mut tail = &rest[index + 3..];
        tail = tail.strip_prefix("era").unwrap_or(tail);
        tail = tail.trim_start();
        tail = tail.strip_prefix('#').unwrap_or(tail);
        tail = tail.trim_start();
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(cam) = digits.parse::<u32>()
            && (1..=8).contains(&cam)
            && !cams.contains(&cam)
        {
            cams.push(cam);
        }
        rest = &rest[index + 3..];
    }
    cams
}

fn mentions_speaker(text: &str) -> bool {
    text.contains("speaker") || text.contains("host")
}

/// Parse a camera number right after a phrase's tail, skipping `cam`/`camera`/`#`.
fn cam_at(tail: &str) -> Option<u32> {
    let mut rest = tail.trim_start();
    if let Some(rest_after) = rest.strip_prefix("camera") {
        rest = rest_after;
    } else if let Some(rest_after) = rest.strip_prefix("cam") {
        rest = rest_after;
    }
    rest = rest.trim_start();
    rest = rest.strip_prefix('#').unwrap_or(rest);
    rest = rest.trim_start();
    let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
    let cam = digits.parse::<u32>().ok()?;
    (1..=8).contains(&cam).then_some(cam)
}

fn cam_after_phrase(text: &str, phrases: &[&str]) -> Option<u32> {
    let mut best: Option<(usize, u32)> = None;
    for phrase in phrases {
        let Some(index) = text.find(phrase) else {
            continue;
        };
        if let Some(cam) = cam_at(&text[index + phrase.len()..])
            && best.is_none_or(|(at, _)| index < at)
        {
            best = Some((index, cam));
        }
    }
    best.map(|(_, cam)| cam)
}

/// A brief cutaway note: `briefly cut to cam 1 here ... then back to cam 2`.
fn brief_cutaway(text: &str) -> Option<(u32, Option<u32>)> {
    let brief = ["briefly", "brief ", "quick cut", "cutaway"]
        .iter()
        .any(|needle| text.contains(needle));
    if !brief {
        return None;
    }
    let cam = cam_after_phrase(
        text,
        &["cut to ", "cut away to ", "cutaway to ", "cut over to "],
    )?;
    let back = cam_after_phrase(text, &["back to ", "return to ", "then back to "]);
    Some((cam, back))
}

/// Whether a note asks for more context before the current entry.
fn more_before_note(text: &str) -> bool {
    [
        "more before",
        "middle of a sentence",
        "mid-sentence",
        "mid sentence",
        "midsentence",
        "cut off the beginning",
        "missing the start",
        "too abrupt a start",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// A crop-side phrase such as "cropped to left side person".
fn crop_side_note(text: &str) -> Option<Side> {
    if crop_negated(text) {
        return None;
    }
    let left = has_word(text, "left");
    let right = has_word(text, "right");
    if left == right {
        return None;
    }
    let cue = [
        "crop", "cropped", "side", "person", "frame", "framed", "shot",
    ]
    .iter()
    .any(|needle| text.contains(needle));
    cue.then_some(if left { Side::Left } else { Side::Right })
}

/// Only a hold/back-to-speaker note pins the face camera; a timing or avoid
/// note that happens to mention the speaker is not a camera instruction.
fn speaker_hold(text: &str) -> bool {
    let negated = text.contains("don't start")
        || text.contains("dont start")
        || text.contains("do not start")
        || text.contains("don't open")
        || text.contains("dont open")
        || text.contains("do not open")
        || text.contains("don't begin")
        || text.contains("dont begin")
        || text.contains("do not begin")
        || text.contains("don't stay")
        || text.contains("dont stay")
        || text.contains("do not stay")
        || text.contains("don't hold")
        || text.contains("dont hold")
        || text.contains("do not hold")
        || text.contains("too long")
        || text.contains("stop holding")
        || text.contains("not stay");
    !negated
        && (text.contains("stay on")
            || text.contains("hold")
            || text.contains("speaker angle")
            || text.contains("back to the speaker")
            || text.contains("back to speaker"))
        && mentions_speaker(text)
}

/// `cam 2 or 3` / `cam 2 and 3` / `cam 2/3` / `cam 2 to 3` is a preference,
/// not a pin.
fn ambiguous_cam_list(text: &str) -> bool {
    let mut rest = text;
    while let Some(index) = rest.find("cam") {
        let mut tail = &rest[index + 3..];
        tail = tail.strip_prefix("era").unwrap_or(tail);
        tail = tail.trim_start();
        tail = tail.strip_prefix('#').unwrap_or(tail);
        tail = tail.trim_start();
        let digits = tail.chars().take_while(char::is_ascii_digit).count();
        let after = tail[digits..].trim_start();
        if (after.starts_with("or ")
            || after.starts_with("and ")
            || after.starts_with('/')
            || after.starts_with("to "))
            && after.chars().any(|ch| ch.is_ascii_digit())
        {
            return true;
        }
        rest = &rest[index + 3..];
    }
    false
}

/// The camera right after the first "avoid cam"/"not cam" phrase.
fn first_avoid_cam(text: &str) -> Option<u32> {
    let mut best: Option<(usize, u32)> = None;
    for phrase in ["avoid camera", "avoid cam", "not camera", "not cam"] {
        let Some(index) = text.find(phrase) else {
            continue;
        };
        let mut tail = &text[index + phrase.len()..];
        tail = tail.trim_start();
        tail = tail.strip_prefix('#').unwrap_or(tail);
        tail = tail.trim_start();
        let digits: String = tail.chars().take_while(char::is_ascii_digit).collect();
        if let Ok(cam) = digits.parse::<u32>()
            && (1..=8).contains(&cam)
            && best.is_none_or(|(at, _)| index < at)
        {
            best = Some((index, cam));
        }
    }
    best.map(|(_, cam)| cam)
}

#[derive(Clone, Copy, PartialEq)]
enum WindowCue {
    Start,
    End,
}

fn window_cue(text: &str) -> Option<WindowCue> {
    // "cut off"/"clipped" is a Cutoff, not an edge trim.
    let negated = [
        "don't trim",
        "dont trim",
        "do not trim",
        "don't end",
        "dont end",
        "do not end",
        "don't start",
        "dont start",
        "do not start",
        "don't begin",
        "dont begin",
        "do not begin",
        "don't open",
        "dont open",
        "do not open",
    ]
    .iter()
    .any(|needle| text.contains(needle));
    if negated {
        return None;
    }
    let start = [
        "start with",
        "start on",
        "start at",
        "begin with",
        "begin on",
        "open on",
        "open with",
    ]
    .iter()
    .any(|needle| text.contains(needle));
    let end = ["trim the end", "trim end", "end early"]
        .iter()
        .any(|needle| text.contains(needle));
    match (start, end) {
        (true, false) => Some(WindowCue::Start),
        (false, true) => Some(WindowCue::End),
        _ => None,
    }
}

fn avoid_note(text: &str) -> bool {
    text.contains("avoid cam")
        || text.contains("avoid camera")
        || text.contains("not cam")
        || text.contains("not camera")
}

fn cutoff_note(text: &str) -> bool {
    let negated = text.contains("don't cut")
        || text.contains("dont cut")
        || text.contains("do not cut")
        || text.contains("not cut")
        || text.contains("isn't cut")
        || text.contains("not clipped")
        || text.contains("isn't clipped");
    let audio = ["mic", "audio", "sound"]
        .iter()
        .any(|needle| text.contains(needle));
    !negated
        && !audio
        && [
            "cut off",
            "cut short",
            "clipped",
            "ends early",
            "ends too soon",
        ]
        .iter()
        .any(|needle| text.contains(needle))
}

fn has_word(text: &str, word: &str) -> bool {
    text.split(|ch: char| !ch.is_ascii_alphanumeric())
        .any(|part| part == word)
}

fn crop_adjust_note(text: &str) -> Option<(f64, f64)> {
    let negated = text.contains("don't")
        || text.contains("dont")
        || text.contains("do not")
        || has_word(text, "not");
    if negated {
        return None;
    }
    let tighter = ["tighter", "tighten", "zoom in", "closer"]
        .iter()
        .any(|needle| text.contains(needle));
    let looser = ["looser", "loosen", "zoom out", "wider", "widen"]
        .iter()
        .any(|needle| text.contains(needle));
    let left = has_word(text, "left");
    let right = has_word(text, "right");
    let scale = if tighter && !looser {
        0.9
    } else if looser && !tighter {
        1.1
    } else {
        1.0
    };
    let shift = if left && !right {
        -0.05
    } else if right && !left {
        0.05
    } else {
        0.0
    };
    (scale != 1.0 || shift != 0.0).then_some((scale, shift))
}

fn crop_negated(text: &str) -> bool {
    text.contains("don't")
        || text.contains("dont")
        || text.contains("do not")
        || has_word(text, "not")
}

fn crop_anchor_note(text: &str) -> bool {
    [
        "crop here",
        "anchor",
        "on the subject",
        "subject here",
        "center on",
        "centre on",
        "crop the subject",
        "follow the subject",
        "keep the crop",
    ]
    .iter()
    .any(|needle| text.contains(needle))
}

/// Map a case's anchor clock to `(source_start, source_end)` seconds.
fn source_window(
    project: &Project,
    sequence: Option<u32>,
    note: &Note<'_>,
) -> Option<(u32, f64, f64)> {
    let time = note.time_ms / 1000.0;
    if let Some(id) = note.clock.strip_prefix("source:") {
        let asset = id.parse::<u32>().ok()?;
        let duration = project
            .media
            .iter()
            .find(|media| media.id == asset)?
            .duration()?;
        return Some((asset, time, secs_f64(&duration)));
    }
    if let Some(id) = note.clock.strip_prefix("group:") {
        let group = project
            .groups
            .iter()
            .find(|group| group.id.to_string() == id)?;
        for part in &group.parts {
            let start = secs_f64(&part.group_start);
            let end = start + secs_f64(&part.duration);
            if time >= start && time < end {
                let offset = time - start;
                return Some((
                    part.asset,
                    secs_f64(&part.file_start) + offset,
                    secs_f64(&part.file_start) + secs_f64(&part.duration),
                ));
            }
        }
        return None;
    }
    let sequence = project.sequence(sequence?)?;
    // Notes are stored to the millisecond while clip edges are exact
    // rationals, so a note at 443/24 s can land a fraction of a millisecond
    // before the edge. Treat that as the next segment's boundary.
    const EDGE_EPS: f64 = 0.002;
    for track in &sequence.timeline.tracks {
        if track.kind != TrackKind::Video {
            continue;
        }
        let segments = &track.segments;
        let mut at = 0.0;
        for (index, segment) in segments.iter().enumerate() {
            let duration = secs_f64(&segment.duration());
            let end = at + duration;
            let inside = time >= at - EDGE_EPS && time < end - EDGE_EPS;
            if inside {
                match segment {
                    Segment::Clip(clip) => {
                        let offset = (time - at).max(0.0) * secs_f64(&clip.speed);
                        return Some((
                            clip.asset,
                            secs_f64(&clip.asset_in) + offset,
                            secs_f64(&clip.asset_out),
                        ));
                    }
                    Segment::Gap(_) => {
                        // A gap in a derived sequence skips over source, but the
                        // clock still maps forward: the next clip's in-point
                        // minus the remaining gap is the source time under it.
                        let mut next_at = end;
                        for next in &segments[index + 1..] {
                            if let Segment::Clip(clip) = next {
                                let remaining = (next_at - time).max(0.0);
                                let start = (secs_f64(&clip.asset_in)
                                    - remaining * secs_f64(&clip.speed))
                                .max(0.0);
                                return Some((clip.asset, start, secs_f64(&clip.asset_in)));
                            }
                            next_at += secs_f64(&next.duration());
                        }
                    }
                    _ => {}
                }
            }
            // Gaps consume timeline time too; advancing only past clips would
            // under-count every preceding gap.
            at = end;
        }
    }
    None
}

/// Build pins and avoid-cams from the live annotation cases.
pub fn corrections_from_cases(
    project: &Project,
    sequence: Option<u32>,
    cases: &[Case],
    face_cam: u32,
) -> Corrections {
    corrections_from_cases_with_words(project, sequence, cases, face_cam, &[])
}

/// Build corrections with transcript words available for sentence-boundary
/// notes such as "was there more before this?".
pub fn corrections_from_cases_with_words(
    project: &Project,
    sequence: Option<u32>,
    cases: &[Case],
    face_cam: u32,
    words: &[Word],
) -> Corrections {
    let mut corrections = Corrections::default();
    let mut window_start: Option<(f64, String)> = None;
    let mut window_end: Option<(f64, String)> = None;
    let mut window_asset: Option<u32> = None;
    let mut crop_scale = 1.0;
    let mut crop_shift = 0.0;
    let mut crop_sources: Vec<String> = Vec::new();
    for note in notes(cases, sequence) {
        let cams = named_cams(&note.text);
        if avoid_note(&note.text) {
            match first_avoid_cam(&note.text) {
                Some(cam) => corrections.avoid.push(Avoid {
                    cam,
                    sequence,
                    sources: vec![note.id.to_string()],
                }),
                None => corrections.unresolved.push(note.category.to_string()),
            }
            continue;
        }
        if more_before_note(&note.text)
            && !words.is_empty()
            && let Some((asset, at, _)) = source_window(project, sequence, &note)
        {
            let sentences = sentences_from_words(words);
            let boundary = sentences
                .iter()
                .rfind(|sentence| secs_f64(&sentence.start) < at - 0.05)
                .map(|sentence| secs_f64(&sentence.start));
            let Some(boundary) = boundary.filter(|value| *value < at) else {
                corrections.unresolved.push(note.category.to_string());
                continue;
            };
            if window_asset.is_some_and(|current| current != asset) {
                corrections.unresolved.push(note.category.to_string());
                continue;
            }
            window_asset = Some(asset);
            if window_start
                .as_ref()
                .is_none_or(|(value, _)| boundary < *value)
            {
                window_start = Some((boundary, note.id.to_string()));
            }
            continue;
        }
        if let Some((brief_cam, back_cam)) = brief_cutaway(&note.text) {
            let Some((_, start, end)) = source_window(project, sequence, &note) else {
                corrections.unresolved.push(note.category.to_string());
                continue;
            };
            let cut_end = (start + BRIEF_CUTAWAY).min(end);
            if cut_end <= start {
                corrections.unresolved.push(note.category.to_string());
                continue;
            }
            corrections.pins.push(Pin {
                start,
                end: cut_end,
                cam: brief_cam,
                crop_side: crop_side_note(&note.text),
                sequence,
                sources: vec![note.id.to_string()],
            });
            if let Some(back_cam) = back_cam
                && cut_end < end
            {
                corrections.pins.push(Pin {
                    start: cut_end,
                    end,
                    cam: back_cam,
                    crop_side: None,
                    sequence,
                    sources: vec![note.id.to_string()],
                });
            }
            continue;
        }
        let cam = if ambiguous_cam_list(&note.text) {
            None
        } else if cams.len() == 1 {
            Some(cams[0])
        } else if cams.is_empty() && speaker_hold(&note.text) {
            Some(face_cam)
        } else {
            None
        };
        let Some(cam) = cam else {
            let cue = window_cue(&note.text);
            let cutoff = cutoff_note(&note.text);
            if cams.is_empty()
                && matches!(note.category, "timing" | "other")
                && (cue.is_some() || cutoff)
                && let Some((asset, at, _)) = source_window(project, sequence, &note)
            {
                if cue.is_some() && cutoff {
                    corrections.unresolved.push(note.category.to_string());
                    continue;
                }
                if cutoff {
                    corrections.cutoffs.push(Cutoff {
                        at,
                        asset: Some(asset),
                        sequence,
                        sources: vec![note.id.to_string()],
                    });
                    continue;
                }
                if window_asset.is_some_and(|current| current != asset) {
                    corrections.unresolved.push(note.category.to_string());
                    continue;
                }
                window_asset = Some(asset);
                match cue.expect("checked above") {
                    WindowCue::Start => {
                        if window_start.as_ref().is_none_or(|(value, _)| at < *value) {
                            window_start = Some((at, note.id.to_string()));
                        }
                    }
                    WindowCue::End => {
                        if window_end.as_ref().is_none_or(|(value, _)| at > *value) {
                            window_end = Some((at, note.id.to_string()));
                        }
                    }
                }
                continue;
            }
            if cams.is_empty()
                && (note.category == "crop"
                    || ["crop", "framing", "zoom", "reframe"]
                        .iter()
                        .any(|word| note.text.contains(word)))
            {
                let negated = crop_negated(&note.text);
                let adjust = if negated {
                    None
                } else {
                    crop_adjust_note(&note.text)
                };
                let anchored = !negated && crop_anchor_note(&note.text);
                if let Some((scale, shift)) = adjust {
                    crop_scale *= scale;
                    crop_shift += shift;
                    crop_sources.push(note.id.to_string());
                }
                if anchored {
                    match source_window(project, sequence, &note) {
                        Some((asset, at, _)) => corrections.crop_anchors.push(CropAnchor {
                            at,
                            asset: Some(asset),
                            sequence,
                            sources: vec![note.id.to_string()],
                        }),
                        None => {
                            corrections.unresolved.push(note.category.to_string());
                            continue;
                        }
                    }
                }
                if adjust.is_some() || anchored {
                    continue;
                }
            }
            corrections.unresolved.push(note.category.to_string());
            continue;
        };
        let Some((_, start, end)) = source_window(project, sequence, &note) else {
            corrections.unresolved.push(note.category.to_string());
            continue;
        };
        if start < end {
            corrections.pins.push(Pin {
                start,
                end,
                cam,
                crop_side: crop_side_note(&note.text),
                sequence,
                sources: vec![note.id.to_string()],
            });
        }
    }
    if window_start.is_some() || window_end.is_some() {
        let mut sources: Vec<String> = Vec::new();
        if let Some((_, id)) = &window_start {
            sources.push(id.clone());
        }
        if let Some((_, id)) = &window_end {
            sources.push(id.clone());
        }
        corrections.windows.push(Window {
            asset: window_asset,
            start: window_start.map(|(value, _)| value),
            end: window_end.map(|(value, _)| value),
            sequence,
            sources,
        });
    }
    if !crop_sources.is_empty() {
        corrections.crops.push(CropAdjust {
            scale: crop_scale,
            shift_x: crop_shift,
            sequence,
            sources: crop_sources,
        });
    }
    corrections.cutoffs.sort_by(|left, right| {
        left.at
            .total_cmp(&right.at)
            .then_with(|| left.sequence.cmp(&right.sequence))
            .then_with(|| left.asset.cmp(&right.asset))
    });
    corrections.cutoffs.dedup_by(|left, right| {
        left.at == right.at && left.sequence == right.sequence && left.asset == right.asset
    });
    corrections.pins.sort_by(|left, right| {
        left.start
            .total_cmp(&right.start)
            .then_with(|| left.cam.cmp(&right.cam))
    });
    corrections.avoid.sort_by(|left, right| {
        left.cam
            .cmp(&right.cam)
            .then_with(|| left.sequence.cmp(&right.sequence))
    });
    corrections.avoid.dedup();
    corrections.sequence = sequence;
    corrections.unresolved.sort();
    corrections.unresolved.dedup();
    coalesce(&mut corrections);
    corrections
}

fn coalesce(corrections: &mut Corrections) {
    let mut pins: Vec<Pin> = Vec::new();
    for pin in corrections.pins.drain(..) {
        match pins.iter_mut().find(|existing| {
            existing.start == pin.start
                && existing.end == pin.end
                && existing.cam == pin.cam
                && existing.sequence == pin.sequence
        }) {
            Some(existing) => {
                existing.sources.extend(pin.sources);
                existing.sources.sort();
                existing.sources.dedup();
            }
            None => pins.push(pin),
        }
    }
    pins.sort_by(|left, right| {
        left.start
            .total_cmp(&right.start)
            .then_with(|| left.cam.cmp(&right.cam))
    });
    corrections.pins = pins;

    let mut avoid: Vec<Avoid> = Vec::new();
    for rule in corrections.avoid.drain(..) {
        match avoid
            .iter_mut()
            .find(|existing| existing.cam == rule.cam && existing.sequence == rule.sequence)
        {
            Some(existing) => {
                existing.sources.extend(rule.sources);
                existing.sources.sort();
                existing.sources.dedup();
            }
            None => avoid.push(rule),
        }
    }
    avoid.sort_by(|left, right| {
        left.cam
            .cmp(&right.cam)
            .then_with(|| left.sequence.cmp(&right.sequence))
    });
    corrections.avoid = avoid;
}

/// Merge regenerated corrections into an existing file.
///
/// One workspace file serves every sequence, so a write regenerates the
/// written sequence's entries and keeps the others. `--replace` regenerates
/// from scratch (the caller passes an empty file).
pub fn merge_corrections(file: &mut Corrections, fresh: Corrections) {
    let sequence = fresh.sequence;
    // Regenerating one sequence replaces that sequence's entries, so editing a
    // note from "use cam 3" to "use cam 2" (or to avoid) retracts the old pin.
    file.pins.retain(|pin| pin.sequence != sequence);
    file.avoid.retain(|avoid| avoid.sequence != sequence);
    file.windows.retain(|window| window.sequence != sequence);
    file.cutoffs.retain(|cutoff| cutoff.sequence != sequence);
    file.crops.retain(|crop| crop.sequence != sequence);
    file.crop_anchors
        .retain(|anchor| anchor.sequence != sequence);
    extend_corrections(file, fresh);
}

pub(crate) fn extend_corrections(file: &mut Corrections, mut fresh: Corrections) {
    coalesce(&mut fresh);
    let sequence = fresh.sequence;
    file.pins.extend(fresh.pins);
    file.avoid.extend(fresh.avoid);
    file.windows.extend(fresh.windows);
    file.cutoffs.extend(fresh.cutoffs);
    file.crops.extend(fresh.crops);
    file.crop_anchors.extend(fresh.crop_anchors);
    file.pins.sort_by(|left, right| {
        left.start
            .total_cmp(&right.start)
            .then_with(|| left.cam.cmp(&right.cam))
    });
    file.avoid.sort_by(|left, right| {
        left.cam
            .cmp(&right.cam)
            .then_with(|| left.sequence.cmp(&right.sequence))
    });
    file.unresolved.extend(fresh.unresolved);
    file.unresolved.sort();
    file.unresolved.dedup();
    file.sequence = sequence;
    coalesce(file);
}

impl Corrections {
    /// Source times of the active sequence's crop anchors for one asset.
    pub fn crop_anchors_for(&self, active: Option<u32>, asset: u32) -> Vec<f64> {
        let mut out: Vec<f64> = self
            .crop_anchors
            .iter()
            .filter(|anchor| {
                anchor.asset.is_none_or(|value| value == asset)
                    && (anchor.sequence.is_none() || anchor.sequence == active)
            })
            .map(|anchor| anchor.at)
            .collect();
        out.sort_by(f64::total_cmp);
        out.dedup();
        out
    }

    /// The active sequence's crop nudge, specific before global.
    pub fn crop_for(&self, active: Option<u32>) -> Option<(f64, f64)> {
        let specific = self.crops.iter().find(|crop| crop.sequence == active);
        let global = self.crops.iter().find(|crop| crop.sequence.is_none());
        specific.or(global).map(|crop| (crop.scale, crop.shift_x))
    }
}

/// Apply start/end trims to the candidate window, never below one frame.
pub fn adjust_candidate(project: &Project, candidate: &mut Candidate, corrections: &Corrections) {
    let active = (!project.sequences.is_empty()).then(|| project.active_id());
    let candidate_start = secs_f64(&candidate.start);
    let candidate_end = secs_f64(&candidate.end);
    // A derived sequence's note may target a previous sentence just before
    // the chosen window; clamp that reach so another clip on the same asset
    // cannot pull this candidate.
    let near_candidate =
        |value: f64| value >= candidate_start - 15.0 && value <= candidate_end + 15.0;
    let specific = corrections.windows.iter().find(|window| {
        window.sequence.is_some()
            && sequence_applies(project, active, window.sequence)
            && window.asset.is_none_or(|asset| asset == candidate.asset)
            && window
                .start
                .into_iter()
                .chain(window.end)
                .any(near_candidate)
    });
    let global = corrections
        .windows
        .iter()
        .find(|window| window.sequence.is_none());
    let window = specific
        .or(global)
        .filter(|window| window.asset.is_none_or(|asset| asset == candidate.asset));
    let cutoffs: Vec<&Cutoff> = corrections
        .cutoffs
        .iter()
        .filter(|cutoff| {
            cutoff.asset.is_none_or(|asset| asset == candidate.asset)
                && sequence_applies(project, active, cutoff.sequence)
                && near_candidate(cutoff.at)
        })
        .collect();
    if window.is_none() && cutoffs.is_empty() {
        return;
    }
    let Some(fps) = project.fps else {
        return;
    };
    let mut start = secs_f64(&candidate.start);
    let mut end = secs_f64(&candidate.end);
    if let Some(window) = window
        && let Some(value) = window.start
        && value < end
    {
        start = value.max(0.0);
    }
    for cutoff in cutoffs {
        if let Some(word) = candidate
            .words
            .iter()
            .filter(|word| secs_f64(&word.start) <= cutoff.at + 0.05)
            .max_by(|left, right| secs_f64(&left.end).total_cmp(&secs_f64(&right.end)))
        {
            let target = secs_f64(&word.end);
            if target > end {
                end = target;
            }
        }
    }
    if let Some(window) = window
        && let Some(value) = window.end
        && value > start
        && value < end
    {
        end = value;
    }
    if let Some(duration) = project
        .media
        .iter()
        .find(|media| media.id == candidate.asset)
        .and_then(|media| media.duration())
    {
        end = end.min(secs_f64(&duration));
    }
    let start = nle_core::grid_time(Some(&fps), start);
    let end = nle_core::grid_time(Some(&fps), end);
    let Some(frame) = nle_core::frames_to_seconds(1, fps) else {
        return;
    };
    if end > start && end - start >= frame {
        candidate.start = start;
        candidate.end = end;
        candidate
            .words
            .retain(|word| word.end > start && word.start < end);
        candidate.refresh_rationale();
    }
}

#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;
