//! A deterministic summary of an ATEM switcher log.
//!
//! This reuses `nle_core::atem`, the same parser `nile import-atem` builds a
//! timeline from, so a summary cannot disagree with the import's parts and
//! cuts. It reports durations and camera usage; it does not import media.

use std::collections::BTreeMap;
use std::path::Path;

use nle_core::Seconds;
use nle_core::atem::{manifest_part_frames, parse_cam};
use nle_core::time::{frames_to_seconds, rational_ser};
use serde::{Deserialize, Serialize};

use crate::error::CourseError;

/// One part's program.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitcherPart {
    /// Part number from the media filename, or header order.
    pub part: u32,
    /// Part start on the show clock.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Part end, when the log records an off-air marker or a later part.
    #[serde(default, with = "rational_ser::option")]
    pub end: Option<Seconds>,
    /// Program cuts in the part.
    pub cuts: Vec<SwitcherCut>,
}

/// One program cut.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitcherCut {
    /// Cut time on the show clock.
    #[serde(with = "rational_ser")]
    pub at: Seconds,
    /// Switcher source index.
    pub source: u32,
    /// Parsed camera number, when the source name is a camera.
    pub camera: Option<u32>,
    /// Source display name.
    pub name: String,
}

/// One camera's usage across the log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitcherCamera {
    /// Camera number.
    pub camera: u32,
    /// How many cuts put it on air.
    pub cuts: u64,
    /// Total on-air time.
    #[serde(with = "rational_ser")]
    pub on_air: Seconds,
}

/// Everything the inventory reports about a switcher log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SwitcherSummary {
    /// Recording parts in log order.
    pub parts: Vec<SwitcherPart>,
    /// Camera usage, ordered by camera number.
    pub cameras: Vec<SwitcherCamera>,
    /// Program cuts across every part.
    pub cut_count: u64,
    /// Summed part lengths.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
}

/// Lengths that close a part the log never took off air.
///
/// The importer reads a clipgen manifest's part duration first, then the
/// camera file's own length. The summary takes the same two inputs, so an
/// open part ends where the imported timeline ends.
#[derive(Debug, Clone, Default)]
pub struct PartLengths {
    /// A clipgen manifest's JSON, when the log sits beside one.
    pub manifest: Option<serde_json::Value>,
    /// Probed media length in frames, keyed by the file name the log declared.
    pub media: BTreeMap<String, i64>,
}

impl PartLengths {
    /// The length of `part` in frames: manifest first, then the declared file.
    pub fn frames(&self, part: u32, file: Option<&str>, fps: Seconds) -> Option<i64> {
        manifest_part_frames(self.manifest.as_ref(), part, fps)
            .or_else(|| {
                let name = Path::new(file?).file_name()?.to_str()?;
                self.media.get(name).copied()
            })
            .filter(|frames| *frames > 0)
    }
}

/// Parse and summarize `text` at `fps`.
pub fn summarize(text: &str, fps: Seconds) -> Result<SwitcherSummary, CourseError> {
    summarize_with(text, fps, &PartLengths::default())
}

/// Parse and summarize `text`, closing open parts from `lengths`.
pub fn summarize_with(
    text: &str,
    fps: Seconds,
    lengths: &PartLengths,
) -> Result<SwitcherSummary, CourseError> {
    let log = nle_core::atem::parse_log(text, fps)?;
    let zero = Seconds::from_integer(0);
    let mut parts = Vec::new();
    let mut cameras: BTreeMap<u32, (u64, Seconds)> = BTreeMap::new();
    let mut cut_count = 0u64;
    let mut duration = zero;

    for session in &log.sessions {
        // Parts concatenate on the show clock: a stopped recorder leaves a
        // wall-clock hole in `masterTimecode`, not a hole in the programme.
        let part_start = duration;
        let last_cut = session
            .cuts
            .last()
            .map(|cut| cut.frames)
            .unwrap_or(session.start);
        let tail_length = session.end.is_none().then(|| {
            let source = session.cuts.last()?.source;
            let file = session
                .files
                .get(&source)
                .map(String::as_str)
                .or_else(|| log.sources.get(&source)?.file.as_deref());
            lengths.frames(session.part, file, fps)
        });
        let fallback_end = tail_length
            .flatten()
            .and_then(|frames| session.start.checked_add(frames));
        let tail = session
            .end
            .or(fallback_end)
            .unwrap_or(last_cut)
            .max(last_cut);
        let closed = session.end.is_some() || fallback_end.is_some_and(|end| end > last_cut);
        let part_length = seconds_between(tail, session.start, fps)?;
        let part_end = (closed && part_length > zero).then(|| part_start + part_length);
        let mut cuts = Vec::with_capacity(session.cuts.len());
        for (index, cut) in session.cuts.iter().enumerate() {
            let next = session
                .cuts
                .get(index + 1)
                .map(|next| next.frames)
                .unwrap_or(tail);
            let at = part_start + seconds_between(cut.frames, session.start, fps)?;
            let on_air = if next > cut.frames {
                seconds_between(next, cut.frames, fps)?
            } else {
                zero
            };
            let source = log.sources.get(&cut.source);
            let name = source
                .and_then(|source| source.name.clone())
                .unwrap_or_else(|| format!("source {}", cut.source));
            let camera = parse_cam(&name);
            if let Some(camera) = camera {
                let entry = cameras.entry(camera).or_insert((0, zero));
                entry.0 += 1;
                entry.1 += on_air;
            }
            cuts.push(SwitcherCut {
                at,
                source: cut.source,
                camera,
                name,
            });
            cut_count += 1;
        }
        parts.push(SwitcherPart {
            part: session.part,
            start: part_start,
            end: part_end,
            cuts,
        });
        duration += part_length;
    }

    let cameras = cameras
        .into_iter()
        .map(|(camera, (cuts, on_air))| SwitcherCamera {
            camera,
            cuts,
            on_air,
        })
        .collect();
    Ok(SwitcherSummary {
        parts,
        cameras,
        cut_count,
        duration,
    })
}

fn seconds_between(to: i64, from: i64, fps: Seconds) -> Result<Seconds, CourseError> {
    let frames = to.checked_sub(from).ok_or_else(|| {
        CourseError::Invalid(format!("frame {to} is before {from} on the log clock"))
    })?;
    frames_to_seconds(frames, fps)
        .ok_or_else(|| CourseError::Invalid(format!("frame {frames} does not fit the log clock")))
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn summary_matches_the_import_part_and_cut_rules() {
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 3", "CAM 3 01.mp4", "00:00:00:00"),
                ],
            ),
            cut("00:00:02:00", 1, true),
            cut("00:00:04:00", 0, true),
            cut("00:00:06:00", 0, false),
        ]
        .join("\n");
        let summary = summarize(&text, Seconds::from_integer(2)).unwrap();
        assert_eq!(summary.parts.len(), 1);
        assert_eq!(summary.cut_count, 3);
        assert_eq!(summary.duration, Seconds::from_integer(6));
        assert_eq!(summary.parts[0].cuts[1].camera, Some(3));
        let cam3 = summary
            .cameras
            .iter()
            .find(|camera| camera.camera == 3)
            .unwrap();
        assert_eq!(cam3.cuts, 1);
        assert_eq!(cam3.on_air, Seconds::from_integer(2));
        let cam1 = summary
            .cameras
            .iter()
            .find(|camera| camera.camera == 1)
            .unwrap();
        assert_eq!(cam1.cuts, 2);
        assert_eq!(cam1.on_air, Seconds::from_integer(4));
    }

    #[test]
    fn a_stopped_recorder_gap_is_not_a_show_gap() {
        // Part 1 ends at 6 s; the recorder stopped and part 2 starts ten
        // minutes later on the wall clock.
        let text = [
            header(
                "00:00:00:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
            ),
            cut("00:00:06:00", 0, false),
            header(
                "00:10:00:00",
                &[("Camera 1", "CAM 1 02.mp4", "00:10:00:00")],
            ),
            cut("00:10:04:00", 0, false),
        ]
        .join("\n");
        let summary = summarize(&text, Seconds::from_integer(1)).unwrap();
        assert_eq!(summary.parts.len(), 2, "{:?}", summary.parts);
        assert_eq!(summary.parts[0].start, Seconds::from_integer(0));
        assert_eq!(summary.parts[0].end, Some(Seconds::from_integer(6)));
        assert_eq!(
            summary.parts[1].start,
            Seconds::from_integer(6),
            "part 2 starts at part 1's length, not at masterTimecode 10:00"
        );
        assert_eq!(summary.parts[1].cuts[0].at, Seconds::from_integer(6));
        assert_eq!(summary.parts[1].end, Some(Seconds::from_integer(10)));
        assert_eq!(summary.duration, Seconds::from_integer(10));
    }

    #[test]
    fn summary_closes_an_open_part_like_the_import() {
        // The last cut never went off air. Import ends the tail at
        // `session start + manifest part duration`; the summary must agree.
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 2", "CAM 2 01.mp4", "00:00:00:00"),
                ],
            ),
            cut("00:00:01:00", 1, true),
        ]
        .join("\n");
        let lengths = PartLengths {
            manifest: Some(serde_json::json!({
                "isos": [{"cam": 1, "part": 1, "duration": 5}]
            })),
            media: BTreeMap::new(),
        };
        let summary = summarize_with(&text, Seconds::from_integer(1), &lengths).unwrap();
        assert_eq!(summary.parts[0].end, Some(Seconds::from_integer(5)));
        assert_eq!(summary.duration, Seconds::from_integer(5));
        let cam2 = summary
            .cameras
            .iter()
            .find(|camera| camera.camera == 2)
            .unwrap();
        assert_eq!(
            cam2.on_air,
            Seconds::from_integer(4),
            "the last cut runs to the media tail"
        );
    }

    #[test]
    fn summary_uses_media_length_when_there_is_no_manifest() {
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 2", "CAM 2 01.mp4", "00:00:00:00"),
                ],
            ),
            cut("00:00:01:00", 1, true),
        ]
        .join("\n");
        let lengths = PartLengths {
            manifest: None,
            media: BTreeMap::from([("CAM 2 01.mp4".to_string(), 3)]),
        };
        let summary = summarize_with(&text, Seconds::from_integer(1), &lengths).unwrap();
        assert_eq!(summary.parts[0].end, Some(Seconds::from_integer(3)));
        assert_eq!(summary.duration, Seconds::from_integer(3));
    }
}
