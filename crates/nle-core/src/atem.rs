//! ATEM switcher-log parsing: source table, recording parts and program cuts.
//!
//! The log is JSON lines and records what a switcher put on air. Import and
//! analysis share this parser so a summary cannot disagree with the timeline
//! an import builds. It is pure data: no media is read and no project is
//! touched.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use serde_json::Value;

use crate::Seconds;
use crate::time::{nominal_fps, parse_rate, parse_timecode, timecode_to_frames};

mod dve;
pub use dve::{DveOverlay, DveSample, DveTransform};

/// One record of the switcher log.
#[derive(Debug, Deserialize)]
struct Record {
    #[serde(default)]
    sources: Option<Vec<Source>>,
    #[serde(rename = "masterTimecode")]
    master: Option<String>,
    #[serde(rename = "mixEffectBlocks")]
    mix: Option<Vec<MixEffect>>,
    /// ATEM output mode on the header, e.g. `1080p24` or `1080i59.94`.
    #[serde(rename = "videoMode")]
    video_mode: Option<String>,
}

/// One declared input in the switcher's source table.
#[derive(Debug, Clone, Deserialize)]
pub struct Source {
    /// The input index (`_index_`).
    #[serde(rename = "_index_")]
    pub index: Option<u32>,
    /// Display name, e.g. `Camera 3`.
    pub name: Option<String>,
    /// Declared media file, relative to the log or absolute.
    pub file: Option<String>,
    /// The input's media start timecode.
    #[serde(rename = "startTimecode")]
    pub start: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MixEffect {
    source: Option<u32>,
    #[serde(rename = "onAir")]
    on_air: Option<bool>,
    #[serde(default, rename = "upstreamKeys")]
    upstream_keys: Option<Vec<dve::KeyUpdate>>,
}

/// One program cut, in frames from the log's session clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cut {
    /// Cut time in frames from the log's session clock.
    pub frames: i64,
    /// The source index on air from this cut.
    pub source: u32,
}

/// One recording part: a session between two media headers.
#[derive(Debug, Clone, PartialEq)]
pub struct Session {
    /// The part's start timecode in frames.
    pub start: i64,
    /// The part number named by the media files.
    pub part: u32,
    /// The part's off-air time in frames, when the log records one.
    pub end: Option<i64>,
    /// Program cuts in show order, starting at `start`.
    pub cuts: Vec<Cut>,
    /// The source file this part's header declared for each input. The
    /// global table merges every header, so it would name the last part's
    /// file; each session keeps its own.
    pub files: BTreeMap<u32, String>,
    /// On-air upstream-key DVE spans with their transform samples.
    pub dve_overlays: Vec<DveOverlay>,
}

struct Header {
    at: usize,
    start: i64,
    media_start: Option<i64>,
    part: u32,
    files: BTreeMap<u32, String>,
}

/// A parsed switcher log.
#[derive(Debug, Default)]
pub struct Log {
    /// The merged source table by input index.
    pub sources: BTreeMap<u32, Source>,
    /// The recording parts in log order.
    pub sessions: Vec<Session>,
}

/// Why a switcher log could not be parsed.
#[derive(Debug, thiserror::Error)]
pub enum AtemError {
    /// The file held no JSON records.
    #[error("empty switcher log: no JSON lines")]
    Empty,
    /// No header line declared camera media.
    #[error("switcher log has no media header (a `sources[]` line naming Camera N files)")]
    NoHeader,
    /// No part produced a program cut.
    #[error("switcher log has no program cuts")]
    NoCuts,
    /// An unindexed re-declared source cannot get a fresh `u32` index.
    #[error("switcher log source index overflows")]
    SourceIndexOverflow,
}

fn records(text: &str) -> Result<Vec<Record>, AtemError> {
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        // A junk line is skipped, like clipgen; a log where every line is
        // junk still fails below (no header / no records).
        if let Ok(record) = serde_json::from_str(line) {
            out.push(record);
        }
        let _ = n;
    }
    if out.is_empty() {
        return Err(AtemError::Empty);
    }
    Ok(out)
}

/// Exact frame rate named by an ATEM `videoMode` header (`1080p24`,
/// `2160p29.97`, `1080i59.94`). Unknown/malformed modes return `None`.
pub fn video_mode_fps(mode: &str) -> Option<Seconds> {
    let mode = mode.trim();
    let split = mode
        .char_indices()
        .rev()
        .find(|&(_, c)| matches!(c, 'p' | 'P' | 'i' | 'I'))?
        .0;
    let suffix = &mode[split + 1..];
    let rate = match suffix {
        "23.976" | "23.98" => Seconds::new(24_000, 1001),
        "29.97" => Seconds::new(30_000, 1001),
        "47.95" => Seconds::new(48_000, 1001),
        "59.94" => Seconds::new(60_000, 1001),
        "119.88" => Seconds::new(120_000, 1001),
        _ => {
            let n: i64 = suffix.parse().ok()?;
            if n <= 0 {
                return None;
            }
            Seconds::from_integer(n)
        }
    };
    Some(rate)
}

/// The exact frame rate of the first parseable `videoMode` header in a
/// switcher log (a malformed earlier mode does not mask a later valid one).
pub fn log_video_mode_fps(text: &str) -> Option<Seconds> {
    let records = records(text).ok()?;
    records
        .iter()
        .filter_map(|record| record.video_mode.as_deref())
        .find_map(video_mode_fps)
}

/// Camera number from a source name: `CAM 3`, `Camera 3`, `camera 03`.
pub fn parse_cam(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    let rest = &upper[upper.find("CAM")? + 3..];
    let rest = rest.strip_prefix("ERA").unwrap_or(rest);
    let text: String = rest
        .trim_start()
        .chars()
        .take_while(char::is_ascii_digit)
        .collect();
    text.parse().ok()
}

/// Part number from an ISO filename: `<prefix> CAM 3 04.mp4` → 4.
pub fn parse_part(file: &str) -> Option<u32> {
    let name = Path::new(file).file_name()?.to_string_lossy();
    let upper = name.to_ascii_uppercase();
    let rest = &upper[upper.find("CAM")? + 3..];
    let rest = rest.strip_prefix("ERA").unwrap_or(rest);
    let mut fields = rest.split_whitespace();
    let _cam = fields.next()?;
    let part = fields.next()?;
    let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
    digits.parse().ok()
}

/// Frames of a part from the program table only (no ISO). Used for a
/// program-graphic tail, where no camera file exists.
pub fn manifest_program_frames(manifest: Option<&Value>, part: u32, fps: Seconds) -> Option<i64> {
    let manifest = manifest?;
    let program = manifest.get("program")?;
    let seconds = program
        .get("parts")
        .and_then(Value::as_array)
        .and_then(|parts| {
            parts
                .iter()
                .find(|p| p.get("part").and_then(Value::as_u64) == Some(part as u64))
                .and_then(|p| p.get("duration"))
        })
        .or_else(|| (part == 1).then(|| program.get("duration")).flatten())?;
    manifest_frames(seconds, fps)
}

/// Manifest durations are exact decimal/rational seconds, rounded half away
/// from zero to whole frames like every other imported boundary. An
/// unrepresentably large value saturates to `i64::MAX` so the caller's
/// checked frame addition still refuses it as an overflowing tail.
fn manifest_frames(seconds: &Value, fps: Seconds) -> Option<i64> {
    let text = match seconds {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let duration = match crate::time::parse_time(&text) {
        Ok(duration) => duration,
        Err(_) => {
            let value: f64 = text.parse().ok()?;
            // Preserve the old saturating cast boundaries: +inf/overflow and
            // NaN/negative values must not collapse to "no manifest" (which
            // would fall back to the media length instead of refusing/skipping).
            if value.is_nan() || value == f64::NEG_INFINITY || value < 0.0 {
                return Some(0);
            }
            if value == f64::INFINITY || value >= i64::MAX as f64 {
                return Some(i64::MAX);
            }
            Seconds::approximate_float(value)?
        }
    };
    Some(crate::time::whole_frames(duration, fps).unwrap_or(i64::MAX))
}

/// A clipgen manifest's length for `part`, in frames.
///
/// Import and analysis share this lookup: an ISO wins, then the program's
/// part, then the whole program for part 1. A manifest without a matching
/// entry leaves the part open.
pub fn manifest_part_frames(manifest: Option<&Value>, part: u32, fps: Seconds) -> Option<i64> {
    let manifest = manifest?;
    let iso = manifest
        .get("isos")
        .and_then(Value::as_array)
        .and_then(|isos| {
            isos.iter()
                .find(|iso| iso.get("part").and_then(Value::as_u64) == Some(part as u64))
                .and_then(|iso| iso.get("duration"))
        });
    let seconds = iso
        .or_else(|| {
            manifest
                .get("program")?
                .get("parts")?
                .as_array()?
                .iter()
                .find(|p| p.get("part").and_then(Value::as_u64) == Some(part as u64))
                .and_then(|p| p.get("duration"))
        })
        .or_else(|| {
            (part == 1)
                .then(|| manifest.get("program")?.get("duration"))
                .flatten()
        })?;
    manifest_frames(seconds, fps)
}

/// The file a clipgen manifest names for camera `cam`, part `part`.
///
/// An entry without `part` belongs to part 1, like [`manifest_part_frames`].
/// Import resolves the ISO beside the manifest when the log's declared file
/// is missing; analysis uses the same lookup for an open part's media length.
pub fn manifest_iso_file(manifest: Option<&Value>, cam: u32, part: u32) -> Option<PathBuf> {
    let isos = manifest?.get("isos")?.as_array()?;
    isos.iter()
        .find(|iso| {
            iso.get("cam").and_then(Value::as_u64) == Some(cam as u64)
                && iso
                    .get("part")
                    .and_then(Value::as_u64)
                    .map_or(part == 1, |p| p == part as u64)
        })
        .and_then(|iso| iso.get("file"))
        .and_then(Value::as_str)
        .map(PathBuf::from)
}

/// A clipgen manifest's show frame rate (`timelineFps`), when parseable.
///
/// Import and analysis derive a missing project rate from this one field, so
/// both read the same exact rational (`30000/1001`, `29.97`, `24`).
pub fn manifest_timeline_fps(manifest: &Value) -> Option<Seconds> {
    let text = match manifest.get("timelineFps")? {
        Value::String(text) => text.trim().to_string(),
        Value::Number(number) => number.to_string(),
        _ => return None,
    };
    let rate = match text.as_str() {
        "23.976" => Seconds::new(24000, 1001),
        "29.97" => Seconds::new(30000, 1001),
        "59.94" => Seconds::new(60000, 1001),
        _ => parse_rate(&text).or_else(|| {
            text.parse::<f64>()
                .ok()
                .and_then(Seconds::approximate_float)
        })?,
    };
    (rate > Seconds::from_integer(0)).then_some(rate)
}

fn frames(tc: Option<&str>, fps: Seconds) -> Option<i64> {
    let text = tc?;
    // `;` is the drop-frame marker only at a drop-frame rate (30/1.001 or
    // 60/1.001). A 25 fps log that happens to use `;` is still non-drop.
    let drop_frame =
        text.contains(';') && *fps.denom() == 1001 && matches!(nominal_fps(fps), 30 | 60);
    let tc = parse_timecode(text).ok()?;
    timecode_to_frames(tc, fps, drop_frame)
}

/// Parse the log with `fps`; unresolved part tails stay `None`.
pub fn parse_log(text: &str, fps: Seconds) -> Result<Log, AtemError> {
    let records = records(text)?;

    // Headers: a `sources[]` line with at least one camera file. A mid-log
    // re-declaration of a single input is not a session; the media start
    // timecode (or, without timecodes, the part number) distinguishes them.
    let mut headers: Vec<Header> = Vec::new();
    for (i, rec) in records.iter().enumerate() {
        let Some(list) = &rec.sources else { continue };
        let media: Vec<&Source> = list
            .iter()
            .filter(|s| s.file.is_some() && s.name.as_deref().and_then(parse_cam).is_some())
            .collect();
        if media.is_empty() {
            continue;
        }
        // A version-less single-source line is only a re-declaration when it
        // repeats the previous part's media start (checked below). A single
        // camera that rolls into a second part still has a new start timecode.
        let media_start = frames(media[0].start.as_deref(), fps);
        let start = frames(rec.master.as_deref(), fps)
            .or(media_start)
            .unwrap_or(0);
        let part = media[0]
            .file
            .as_deref()
            .and_then(parse_part)
            .unwrap_or(headers.len() as u32 + 1);
        if let Some(prev) = headers.last() {
            match (media_start, prev.media_start) {
                (Some(now), Some(before)) if now >= 0 && before >= 0 => {
                    if now <= before.saturating_add(1) {
                        continue;
                    }
                }
                _ => {
                    if part <= prev.part {
                        continue;
                    }
                }
            }
        }
        let files = list
            .iter()
            .enumerate()
            .filter_map(|(pos, source)| {
                Some((source.index.unwrap_or(pos as u32), source.file.clone()?))
            })
            .collect();
        headers.push(Header {
            at: i,
            start,
            media_start,
            part,
            files,
        });
    }
    if headers.is_empty() {
        return Err(AtemError::NoHeader);
    }

    // Merge the global source table. A header's unindexed list is a full
    // source table, so its position is the input index; a mid-log partial
    // re-declaration without `_index_` has no reliable index and must not
    // overwrite an existing header source, so keep it under a fresh index
    // (as the old `sources.len()` fallback did).
    let mut sources: BTreeMap<u32, Source> = BTreeMap::new();
    let mut header_cursor = 0;
    for (rec_idx, rec) in records.iter().enumerate() {
        let is_header = headers
            .get(header_cursor)
            .is_some_and(|header| header.at == rec_idx);
        if is_header {
            header_cursor += 1;
        }
        let Some(list) = &rec.sources else { continue };
        for (pos, source) in list.iter().enumerate() {
            let index = match source.index {
                Some(index) => index,
                None if is_header => pos as u32,
                None => match sources.keys().next_back() {
                    None => 0,
                    Some(max) => max.checked_add(1).ok_or(AtemError::SourceIndexOverflow)?,
                },
            };
            let entry = sources.entry(index).or_insert_with(|| source.clone());
            if source.name.is_some() {
                entry.name = source.name.clone();
            }
            if source.file.is_some() {
                entry.file = source.file.clone();
            }
            if source.start.is_some() {
                entry.start = source.start.clone();
            }
        }
    }

    let sessions = parse_sessions(&records, &headers, fps);
    if sessions.is_empty() {
        return Err(AtemError::NoCuts);
    }
    Ok(Log { sources, sessions })
}

fn parse_sessions(records: &[Record], headers: &[Header], fps: Seconds) -> Vec<Session> {
    let mut sessions = Vec::new();
    for (si, header) in headers.iter().enumerate() {
        let at = header.at;
        let start = header.start;
        let part = header.part;
        let stop = headers.get(si + 1).map_or(records.len(), |h| h.at);
        let header_me = records[at].mix.as_ref().and_then(|m| m.first());
        let mut current = header_me.and_then(|m| m.source);
        let mut cuts = Vec::new();
        if let Some(source) = current {
            cuts.push(Cut {
                frames: start,
                source,
            });
        }
        let mut end = None;
        for rec in &records[(at + 1).min(stop)..stop] {
            let Some(me) = rec.mix.as_ref().and_then(|m| m.first()) else {
                continue;
            };
            let at = frames(rec.master.as_deref(), fps);
            if me.on_air == Some(false) {
                end = at.or(end);
                break;
            }
            if let Some(source) = me.source
                && Some(source) != current
            {
                cuts.push(Cut {
                    frames: at.unwrap_or(start),
                    source,
                });
                current = Some(source);
            }
        }
        if cuts.is_empty() {
            continue;
        }
        if end.is_some_and(|e| e <= start) {
            continue;
        }
        if cuts[0].frames > start {
            cuts.insert(
                0,
                Cut {
                    frames: start,
                    source: cuts[0].source,
                },
            );
        }
        let dve_overlays = dve::parse(&records[at..stop], start, end, fps);
        sessions.push(Session {
            start,
            part,
            end,
            cuts,
            files: header.files.clone(),
            dve_overlays,
        });
    }
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fps() -> Seconds {
        Seconds::new(30, 1)
    }

    fn header(master: &str, files: &[(&str, &str, &str)]) -> String {
        let sources: Vec<String> = files
            .iter()
            .enumerate()
            .map(|(i, (name, file, start))| {
                format!(
                    r#"{{"_index_":{i},"name":"{name}","file":"{file}","startTimecode":"{start}"}}"#
                )
            })
            .collect();
        format!(
            r#"{{"version":1,"masterTimecode":"{master}","mixEffectBlocks":[{{"source":0,"onAir":true}}],"sources":[{}]}}"#,
            sources.join(",")
        )
    }

    fn cut(master: &str, source: u32, on_air: bool) -> String {
        format!(
            r#"{{"masterTimecode":"{master}","mixEffectBlocks":[{{"source":{source},"onAir":{on_air}}}]}}"#
        )
    }

    #[test]
    fn cuts_parts_and_redeclarations() {
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 2", "CAM 2 01.mp4", "00:00:00:00"),
                ],
            ),
            cut("00:00:02:00", 1, true),
            cut("00:00:04:00", 1, false),
            // A second part: its own start timecode, in its own file.
            header(
                "00:00:04:00",
                &[
                    ("Camera 1", "CAM 1 02.mp4", "00:00:04:00"),
                    ("Camera 2", "CAM 2 02.mp4", "00:00:04:00"),
                ],
            ),
            cut("00:00:05:00", 0, true),
            cut("00:00:07:00", 0, false),
            // A mid-log state dump: same media start, current master — not a part.
            header(
                "00:00:07:00",
                &[
                    ("Camera 1", "CAM 1 02.mp4", "00:00:04:00"),
                    ("Camera 2", "CAM 2 02.mp4", "00:00:04:00"),
                ],
            ),
            cut("00:00:08:00", 1, true),
        ]
        .join("\n");

        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 2, "{:?}", log.sessions);
        assert_eq!(log.sessions[0].part, 1);
        assert_eq!(log.sessions[0].cuts.len(), 2);
        assert_eq!(log.sessions[0].cuts[0].frames, 0);
        assert_eq!(log.sessions[0].cuts[1].frames, 60);
        assert_eq!(log.sessions[1].part, 2);
        assert_eq!(log.sessions[1].start, 120);
        assert_eq!(log.sessions[1].cuts[0].frames, 120);
        assert_eq!(log.sessions[1].end, Some(210));
        assert_eq!(log.sessions[0].files[&0], "CAM 1 01.mp4");
        assert_eq!(log.sessions[0].files[&1], "CAM 2 01.mp4");
        assert_eq!(log.sessions[1].files[&0], "CAM 1 02.mp4");
        assert_eq!(log.sessions[1].files[&1], "CAM 2 02.mp4");
    }

    #[test]
    fn headers_without_index_keep_their_own_file_map() {
        let text = [
            r#"{"version":1,"masterTimecode":"00:00:00:00","mixEffectBlocks":[{"source":0,"onAir":true}],"sources":[{"name":"Camera 1","file":"red.mp4","startTimecode":"00:00:00:00"}]}"#.to_string(),
            cut("00:00:02:00", 0, false),
            r#"{"version":1,"masterTimecode":"00:00:04:00","mixEffectBlocks":[{"source":0,"onAir":true}],"sources":[{"name":"Camera 1","file":"green.mp4","startTimecode":"00:00:04:00"}]}"#.to_string(),
            cut("00:00:06:00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 2, "{:?}", log.sessions);
        assert_eq!(log.sessions[0].files[&0], "red.mp4");
        assert_eq!(log.sessions[1].files[&0], "green.mp4");
    }

    #[test]
    fn partial_redeclaration_without_index_keeps_existing_sources() {
        let text = [
            r#"{"version":1,"masterTimecode":"00:00:00:00","mixEffectBlocks":[{"source":0,"onAir":true}],"sources":[{"name":"Camera 1","file":"CAM 1 01.mp4","startTimecode":"00:00:00:00"},{"name":"Camera 2","file":"CAM 2 01.mp4","startTimecode":"00:00:00:00"}]}"#.to_string(),
            cut("00:00:02:00", 1, true),
            // A mid-log partial re-declaration without `_index_` repeats the
            // header media start, so it is not a header and must not take
            // source 0's slot in the merged table.
            r#"{"masterTimecode":"00:00:03:00","mixEffectBlocks":[{"source":1,"onAir":true}],"sources":[{"name":"Camera 3","file":"CAM 3 99.mp4","startTimecode":"00:00:00:00"}]}"#.to_string(),
            cut("00:00:05:00", 0, true),
            cut("00:00:07:00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 1, "{:?}", log.sessions);
        assert_eq!(log.sources[&0].name.as_deref(), Some("Camera 1"));
        assert_eq!(log.sources[&0].file.as_deref(), Some("CAM 1 01.mp4"));
        assert_eq!(log.sources[&1].name.as_deref(), Some("Camera 2"));
        assert_eq!(log.sources[&1].file.as_deref(), Some("CAM 2 01.mp4"));
        assert_eq!(log.sources[&2].name.as_deref(), Some("Camera 3"));
        assert_eq!(log.sources[&2].file.as_deref(), Some("CAM 3 99.mp4"));
    }

    #[test]
    fn source_index_overflow_refuses() {
        let text = [
            header(
                "00:00:00:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
            ),
            r#"{"sources":[{"_index_":4294967295,"name":"x"},{"name":"y"}]}"#.to_string(),
        ]
        .join("\n");
        assert!(matches!(
            parse_log(&text, fps()),
            Err(AtemError::SourceIndexOverflow)
        ));
    }

    #[test]
    fn header_compare_at_max_frames_does_not_overflow() {
        let fps = Seconds::new(i64::MAX, 1);
        let text = [
            header(
                "00:00:01:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:01:00")],
            ),
            header(
                "00:00:01:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:01:00")],
            ),
            cut("00:00:01:00", 0, false),
        ]
        .join("\n");
        let _ = parse_log(&text, fps);
    }

    #[test]
    fn head_is_backfilled_and_off_air_ends_the_part() {
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 2", "CAM 2 01.mp4", "00:00:00:00"),
                ],
            ),
            cut("00:00:02:00", 1, true),
            cut("00:00:05:00", 1, false),
        ]
        .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        let s = &log.sessions[0];
        assert_eq!(s.cuts.len(), 2, "{:?}", s.cuts);
        assert_eq!(s.cuts[0].frames, 0);
        assert_eq!(s.cuts[0].source, 0, "the header source covers the run-in");
        assert_eq!(s.cuts[1].frames, 60);
        assert_eq!(s.end, Some(150));
    }

    #[test]
    fn a_part_with_no_cut_still_uses_the_header_source() {
        let text = [
            header(
                "00:00:00:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
            ),
            cut("00:00:01:00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 1);
        assert_eq!(log.sessions[0].cuts.len(), 1);
    }

    #[test]
    fn a_manifest_length_falls_back_from_iso_to_part_to_program() {
        let manifest = serde_json::json!({
            "isos": [{"cam": 1, "part": 1, "duration": "2.5"}],
            "program": {
                "duration": 9,
                "parts": [{"part": 2, "duration": 4}]
            }
        });
        assert_eq!(
            manifest_part_frames(Some(&manifest), 1, fps()),
            Some(75),
            "the ISO wins for part 1"
        );
        assert_eq!(
            manifest_part_frames(Some(&manifest), 2, fps()),
            Some(120),
            "program.parts closes a part with no ISO"
        );
        assert_eq!(
            manifest_part_frames(
                Some(&serde_json::json!({"program": {"duration": 3}})),
                1,
                fps()
            ),
            Some(90),
            "part 1 falls back to the whole program"
        );
        assert_eq!(manifest_part_frames(Some(&manifest), 3, fps()), None);
        assert_eq!(manifest_part_frames(None, 1, fps()), None);
    }

    #[test]
    fn manifest_durations_round_exactly_at_half_frames() {
        let manifest = serde_json::json!({
            "program": {"duration": "2.05"},
            "isos": [{"cam": 1, "part": 1, "file": "x.mp4", "duration": "2.05"}]
        });
        assert_eq!(
            manifest_part_frames(Some(&manifest), 1, fps()),
            Some(62),
            "2.05 s at 30 fps is exactly 61.5 frames, rounded half away from zero"
        );
        assert_eq!(manifest_program_frames(Some(&manifest), 1, fps()), Some(62));
        let huge = serde_json::json!({"program": {"duration": 1e19}});
        assert_eq!(
            manifest_program_frames(Some(&huge), 1, fps()),
            Some(i64::MAX),
            "an overflowing duration still reaches the checked-add refusal"
        );
        for text in ["1e400", "inf"] {
            let manifest = serde_json::json!({
                "program": {"duration": text},
                "isos": [{"cam": 1, "part": 1, "file": "x.mp4", "duration": text}]
            });
            assert_eq!(
                manifest_program_frames(Some(&manifest), 1, fps()),
                Some(i64::MAX),
                "{text:?} overflows to the checked-add refusal, not a media fallback"
            );
            assert_eq!(
                manifest_part_frames(Some(&manifest), 1, fps()),
                Some(i64::MAX),
                "{text:?} part duration overflows too"
            );
        }
        for text in ["NaN", "-5"] {
            let manifest = serde_json::json!({
                "program": {"duration": text},
                "isos": [{"cam": 1, "part": 1, "file": "x.mp4", "duration": text}]
            });
            assert_eq!(
                manifest_program_frames(Some(&manifest), 1, fps()),
                Some(0),
                "{text:?} keeps the cut skipped instead of falling back to media"
            );
            assert_eq!(manifest_part_frames(Some(&manifest), 1, fps()), Some(0));
        }
    }

    #[test]
    fn a_manifest_iso_file_matches_its_camera_and_part() {
        let manifest = serde_json::json!({
            "isos": [
                {"cam": 1, "part": 1, "file": "renamed one.mp4"},
                {"cam": 1, "part": 2, "file": "later.mp4"},
                {"cam": 2, "file": "cam2 part1.mp4"}
            ]
        });
        assert_eq!(
            manifest_iso_file(Some(&manifest), 1, 1),
            Some(PathBuf::from("renamed one.mp4"))
        );
        assert_eq!(
            manifest_iso_file(Some(&manifest), 1, 2),
            Some(PathBuf::from("later.mp4"))
        );
        assert_eq!(
            manifest_iso_file(Some(&manifest), 2, 1),
            Some(PathBuf::from("cam2 part1.mp4")),
            "an ISO without a part names part 1"
        );
        assert_eq!(manifest_iso_file(Some(&manifest), 2, 2), None);
        assert_eq!(manifest_iso_file(None, 1, 1), None);
    }

    #[test]
    fn a_manifest_timeline_fps_parses_like_the_import() {
        assert_eq!(
            manifest_timeline_fps(&serde_json::json!({"timelineFps": 24})),
            Some(Seconds::from_integer(24))
        );
        assert_eq!(
            manifest_timeline_fps(&serde_json::json!({"timelineFps": "30000/1001"})),
            Some(Seconds::new(30_000, 1001))
        );
        assert_eq!(
            manifest_timeline_fps(&serde_json::json!({"timelineFps": "29.97"})),
            Some(Seconds::new(30_000, 1001))
        );
        assert_eq!(
            manifest_timeline_fps(&serde_json::json!({"timelineFps": "2"})),
            Some(Seconds::from_integer(2))
        );
        assert_eq!(manifest_timeline_fps(&serde_json::json!({})), None);
        assert_eq!(
            manifest_timeline_fps(&serde_json::json!({"timelineFps": "pal"})),
            None
        );
    }

    #[test]
    fn cam_and_part_names() {
        assert_eq!(parse_cam("Camera 03"), Some(3));
        assert_eq!(parse_cam("CAM 2"), Some(2));
        assert_eq!(parse_cam("Still 1"), None);
        assert_eq!(parse_part("show CAM 3 04.mp4"), Some(4));
        assert_eq!(parse_part("CAM 1 02.mov"), Some(2));
        assert_eq!(parse_part("logo.png"), None);
    }

    #[test]
    fn junk_lines_do_not_sink_a_log() {
        let text = [
            "not json".to_string(),
            header(
                "00:00:00:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
            ),
            cut("00:00:01:00", 0, false),
        ]
        .join("\n");
        assert_eq!(parse_log(&text, fps()).unwrap().sessions.len(), 1);
    }

    #[test]
    fn a_versionless_first_single_camera_header_is_accepted() {
        let text = [
            r#"{"masterTimecode":"00:00:00:00","mixEffectBlocks":[{"source":0,"onAir":true}],"sources":[{"_index_":0,"name":"Camera 1","file":"CAM 1 01.mp4","startTimecode":"00:00:00:00"}]}"#.to_string(),
            cut("00:00:02:00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 1);
        assert_eq!(log.sessions[0].start, 0);
    }

    #[test]
    fn a_versionless_single_camera_part_is_still_a_part() {
        let text = [
        header("00:00:00:00", &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")]),
        cut("00:00:02:00", 0, false),
        // Part 2: one camera, no `version` (a state dump would repeat the
        // media start; this one advances it).
        "{\"masterTimecode\":\"00:00:04:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 02.mp4\",\"startTimecode\":\"00:00:04:00\"}]}".to_string(),
        cut("00:00:06:00", 0, false),
    ]
    .join("\n");
        let log = parse_log(&text, fps()).unwrap();
        assert_eq!(log.sessions.len(), 2);
        assert_eq!(log.sessions[1].start, 120);
    }

    #[test]
    fn a_drop_frame_semicolon_is_not_lost() {
        let rate = Seconds::new(30_000, 1001);
        let text = [
            header(
                "00:00:00;00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00;00")],
            ),
            cut("00:01:00;00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, rate).unwrap();
        assert_eq!(log.sessions[0].start, 0);
        assert_eq!(log.sessions[0].end, Some(1798));
    }

    #[test]
    fn a_semicolon_at_25fps_is_not_dropped() {
        let rate = Seconds::from_integer(25);
        let text = [
            header(
                "00:00:00;00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00;00")],
            ),
            cut("00:01:00;00", 0, false),
        ]
        .join("\n");
        let log = parse_log(&text, rate).unwrap();
        assert_eq!(log.sessions[0].end, Some(1500));
    }
}

#[test]
fn a_program_table_falls_back_to_the_whole_program() {
    let fps = Seconds::from_integer(30);
    let manifest = serde_json::json!({"program": {"duration": 3}});
    assert_eq!(manifest_program_frames(Some(&manifest), 1, fps), Some(90));
    assert_eq!(manifest_program_frames(Some(&manifest), 2, fps), None);
}

#[test]
fn video_mode_header_rates_are_exact() {
    assert_eq!(video_mode_fps("1080p24"), Some(Seconds::from_integer(24)));
    assert_eq!(video_mode_fps("1080p25"), Some(Seconds::from_integer(25)));
    assert_eq!(video_mode_fps("2160p50"), Some(Seconds::from_integer(50)));
    assert_eq!(
        video_mode_fps("1080p29.97"),
        Some(Seconds::new(30_000, 1001))
    );
    assert_eq!(
        video_mode_fps("1080i59.94"),
        Some(Seconds::new(60_000, 1001))
    );
    assert_eq!(
        video_mode_fps("2160p23.98"),
        Some(Seconds::new(24_000, 1001))
    );
    assert_eq!(video_mode_fps("1080p0"), None);
    assert_eq!(video_mode_fps("pal"), None);
    let text = "{\"version\":1,\"videoMode\":\"1080p24\",\"masterTimecode\":\"00:00:00:00\"}\n";
    assert_eq!(log_video_mode_fps(text), Some(Seconds::from_integer(24)));
    assert_eq!(
        log_video_mode_fps("{\"videoMode\":\"pal\"}\n{\"videoMode\":\"1080p24\"}\n"),
        Some(Seconds::from_integer(24))
    );
    assert_eq!(log_video_mode_fps("not json\n"), None);
}
