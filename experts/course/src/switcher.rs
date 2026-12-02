//! A deterministic summary of an ATEM switcher log.
//!
//! This reuses `nle_core::atem`, the same parser `nile import-atem` builds a
//! timeline from, so a summary cannot disagree with the import's parts and
//! cuts. It reports durations and camera usage; it does not import media.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use nle_core::Seconds;
use nle_core::atem::{manifest_iso_file, manifest_part_frames, manifest_program_frames, parse_cam};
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
    /// Part end: an off-air marker or a later part, else the clipgen
    /// manifest's duration, else the declared media's own length.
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
/// open part ends where the imported timeline ends. Media is keyed by the
/// pool asset's path, resolved exactly as the import resolves it: a relative
/// declaration sits beside the log, never in another shoot that happens to
/// reuse the file name.
#[derive(Debug, Clone, Default)]
pub struct PartLengths {
    /// A clipgen manifest's JSON, when the log sits beside one.
    pub manifest: Option<serde_json::Value>,
    /// Probed media length in frames, keyed by the asset's resolved path.
    pub media: BTreeMap<PathBuf, i64>,
    /// The log's directory: the base for a relative declared file.
    pub log_dir: Option<PathBuf>,
    /// The clipgen manifest's directory: the base for a relative ISO file.
    pub manifest_dir: Option<PathBuf>,
}

impl PartLengths {
    /// The length of `part` in frames: manifest first, then the declared file,
    /// then a manifest-named ISO when the declaration is missing.
    pub fn frames(
        &self,
        part: u32,
        cam: Option<u32>,
        file: Option<&str>,
        fps: Seconds,
    ) -> Option<i64> {
        if cam.is_none() {
            // A program graphic has no camera file: close it from the program
            // table, never from an ISO camera duration.
            return manifest_program_frames(self.manifest.as_ref(), part, fps)
                .filter(|frames| *frames > 0);
        }
        manifest_part_frames(self.manifest.as_ref(), part, fps)
            .or_else(|| file.and_then(|file| self.declared_frames(file)))
            .or_else(|| cam.and_then(|cam| self.iso_frames(cam, part)))
            .filter(|frames| *frames > 0)
    }

    fn declared_frames(&self, file: &str) -> Option<i64> {
        let declared = Path::new(file);
        let path = match (&self.log_dir, declared.is_absolute()) {
            (_, true) | (None, false) => declared.to_path_buf(),
            (Some(dir), false) => dir.join(declared),
        };
        self.lookup(&path)
    }

    fn iso_frames(&self, cam: u32, part: u32) -> Option<i64> {
        let iso = manifest_iso_file(self.manifest.as_ref(), cam, part)?;
        if iso.is_absolute() {
            return self.lookup(&iso);
        }
        self.manifest_dir
            .as_ref()
            .and_then(|dir| self.lookup(&dir.join(&iso)))
            .or_else(|| {
                self.log_dir
                    .as_ref()
                    .and_then(|dir| self.lookup(&dir.join(&iso)))
            })
    }

    fn lookup(&self, path: &Path) -> Option<i64> {
        self.media.get(path).copied().or_else(|| {
            path.canonicalize()
                .ok()
                .and_then(|canonical| self.media.get(&canonical).copied())
        })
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
            let index = session.cuts.last()?.source;
            let source = log.sources.get(&index);
            let file = session
                .files
                .get(&index)
                .map(String::as_str)
                .or_else(|| source.and_then(|source| source.file.as_deref()));
            let cam = source
                .and_then(|source| source.name.as_deref())
                .and_then(parse_cam);
            lengths.frames(session.part, cam, file, fps)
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
    fn a_graphic_tail_uses_the_program_length_not_an_iso() {
        let text = [
            header(
                "00:00:00:00",
                &[
                    ("Camera 1", "CAM 1 01.mp4", "00:00:00:00"),
                    ("Camera 2", "CAM 2 01.mp4", "00:00:00:00"),
                ],
            ),
            // Replace the source table with one that also has a graphic.
            "{\"version\":1,\"masterTimecode\":\"00:00:00:00\",\"mixEffectBlocks\":[{\"source\":0,\"onAir\":true}],\"sources\":[{\"_index_\":0,\"name\":\"Camera 1\",\"file\":\"CAM 1 01.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":1,\"name\":\"Camera 2\",\"file\":\"CAM 2 01.mp4\",\"startTimecode\":\"00:00:00:00\"},{\"_index_\":2,\"name\":\"Media Player 1\"}]}".to_string(),
            cut("00:00:01:00", 2, true),
        ]
        .join("\n");
        let manifest = serde_json::json!({
            "isos": [{"cam": 1, "part": 1, "duration": 5}],
            "program": {"parts": [{"part": 1, "duration": 6}]}
        });
        let lengths = PartLengths {
            manifest: Some(manifest),
            ..PartLengths::default()
        };
        let summary = summarize_with(&text, Seconds::from_integer(30), &lengths).unwrap();
        assert_eq!(summary.parts[0].end, Some(Seconds::from_integer(6)));
        assert_eq!(summary.duration, Seconds::from_integer(6));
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
            ..PartLengths::default()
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
            media: BTreeMap::from([(PathBuf::from("CAM 2 01.mp4"), 3)]),
            ..PartLengths::default()
        };
        let summary = summarize_with(&text, Seconds::from_integer(1), &lengths).unwrap();
        assert_eq!(summary.parts[0].end, Some(Seconds::from_integer(3)));
        assert_eq!(summary.duration, Seconds::from_integer(3));
    }

    #[test]
    fn a_same_named_file_in_another_shoot_does_not_supply_the_tail() {
        // S1's log declares `CAM 2 01.mp4` beside it; S2 has a longer file
        // with the same name. Only the log's own directory may close the part.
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
            media: BTreeMap::from([
                (PathBuf::from("S1/CAM 2 01.mp4"), 2),
                (PathBuf::from("S2/CAM 2 01.mp4"), 8),
            ]),
            log_dir: Some(PathBuf::from("S1")),
            ..PartLengths::default()
        };
        let summary = summarize_with(&text, Seconds::from_integer(1), &lengths).unwrap();
        assert_eq!(
            summary.parts[0].end,
            Some(Seconds::from_integer(2)),
            "the 2 s file beside the log wins over the 8 s namesake in S2"
        );
        assert_eq!(summary.duration, Seconds::from_integer(2));
    }

    #[test]
    fn a_manifest_named_iso_supplies_the_length_when_the_declared_file_is_missing() {
        // The log declares the camera's on-set name; the manifest renames the
        // ISO into `.clipgen/` and carries no duration. Import probes that
        // file, so the summary must too.
        let text = [
            header(
                "00:00:00:00",
                &[("Camera 1", "CAM 1 01.mp4", "00:00:00:00")],
            ),
            cut("00:00:01:00", 0, true),
        ]
        .join("\n");
        let lengths = PartLengths {
            manifest: Some(serde_json::json!({
                "isos": [{"cam": 1, "part": 1, "file": "renamed.mp4"}]
            })),
            media: BTreeMap::from([(PathBuf::from(".clipgen/renamed.mp4"), 4)]),
            log_dir: Some(PathBuf::from(".")),
            manifest_dir: Some(PathBuf::from(".clipgen")),
        };
        let summary = summarize_with(&text, Seconds::from_integer(1), &lengths).unwrap();
        assert_eq!(
            summary.parts[0].end,
            Some(Seconds::from_integer(4)),
            "the manifest ISO file's own length closes the part"
        );
        assert_eq!(summary.duration, Seconds::from_integer(4));
    }
}
