//! ATEM switcher-log parsing: source table, recording parts and program cuts.

use std::collections::BTreeMap;
use std::path::Path;

use serde::Deserialize;
use serde_json::Value;

use nle_core::Seconds;
use nle_core::time::{parse_timecode, timecode_to_frames};

/// One record of the switcher log.
#[derive(Debug, Deserialize)]
struct Record {
    #[serde(default)]
    sources: Option<Vec<Source>>,
    #[serde(rename = "masterTimecode")]
    master: Option<String>,
    #[serde(rename = "mixEffectBlocks")]
    mix: Option<Vec<MixEffect>>,
    /// Present on the first header only; a mid-log state dump omits it.
    #[serde(default)]
    version: Option<Value>,
}

#[derive(Debug, Clone, Deserialize)]
pub(super) struct Source {
    #[serde(rename = "_index_")]
    pub(super) index: Option<u32>,
    pub(super) name: Option<String>,
    pub(super) file: Option<String>,
    #[serde(rename = "startTimecode")]
    pub(super) start: Option<String>,
}

#[derive(Debug, Deserialize)]
struct MixEffect {
    source: Option<u32>,
    #[serde(rename = "onAir")]
    on_air: Option<bool>,
}

/// One program cut, in frames from the log's session clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Cut {
    pub(super) frames: i64,
    pub(super) source: u32,
}

/// One recording part.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Session {
    pub(super) start: i64,
    pub(super) part: u32,
    pub(super) end: Option<i64>,
    pub(super) cuts: Vec<Cut>,
    /// The source file this part's header declared for each input. The
    /// global table merges every header, so it would name the last part's
    /// file; each session keeps its own.
    pub(super) files: BTreeMap<u32, String>,
}

pub(super) struct Header {
    pub(super) at: usize,
    pub(super) start: i64,
    pub(super) media_start: Option<i64>,
    pub(super) part: u32,
    pub(super) files: BTreeMap<u32, String>,
}

#[derive(Debug, Default)]
pub(super) struct Log {
    pub(super) sources: BTreeMap<u32, Source>,
    pub(super) sessions: Vec<Session>,
}

#[derive(Debug, thiserror::Error)]
pub(super) enum AtemError {
    #[error("empty switcher log: no JSON lines")]
    Empty,
    #[error("switcher log has no media header (a `sources[]` line naming Camera N files)")]
    NoHeader,
    #[error("switcher log has no program cuts")]
    NoCuts,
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

/// Camera number from a source name: `CAM 3`, `Camera 3`, `camera 03`.
pub(super) fn parse_cam(name: &str) -> Option<u32> {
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
pub(super) fn parse_part(file: &str) -> Option<u32> {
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

fn frames(tc: Option<&str>, fps: Seconds) -> Option<i64> {
    let text = tc?;
    // `;` is the drop-frame marker only at a drop-frame rate (30/1.001 or
    // 60/1.001). A 25 fps log that happens to use `;` is still non-drop.
    let drop_frame = text.contains(';')
        && *fps.denom() == 1001
        && matches!(nle_core::time::nominal_fps(fps), 30 | 60);
    let tc = parse_timecode(text).ok()?;
    timecode_to_frames(tc, fps, drop_frame)
}

/// Parse the log with `fps`; unresolved part tails stay `None`.
pub(super) fn parse_log(text: &str, fps: Seconds) -> Result<Log, AtemError> {
    let records = records(text)?;
    let mut sources: BTreeMap<u32, Source> = BTreeMap::new();
    for rec in &records {
        let Some(list) = &rec.sources else { continue };
        for source in list {
            let index = source.index.unwrap_or(sources.len() as u32);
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
        let versionless_single = rec.version.is_none() && media.len() < 2;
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
                    if now <= before + 1 {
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
        if headers.is_empty() && versionless_single {
            continue;
        }
        let files = list
            .iter()
            .filter_map(|source| {
                Some((
                    source
                        .index
                        .unwrap_or_else(|| sources.keys().next_back().copied().unwrap_or(0)),
                    source.file.clone()?,
                ))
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
        sessions.push(Session {
            start,
            part,
            end,
            cuts,
            files: header.files.clone(),
        });
    }
    if sessions.is_empty() {
        return Err(AtemError::NoCuts);
    }
    Ok(Log { sources, sessions })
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
