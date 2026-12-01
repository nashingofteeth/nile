//! A deterministic summary of an ATEM switcher log.
//!
//! This reuses `nle_core::atem`, the same parser `nile import-atem` builds a
//! timeline from, so a summary cannot disagree with the import's parts and
//! cuts. It reports durations and camera usage; it does not import media.

use std::collections::BTreeMap;

use nle_core::Seconds;
use nle_core::atem::parse_cam;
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

/// Parse and summarize `text` at `fps`.
pub fn summarize(text: &str, fps: Seconds) -> Result<SwitcherSummary, CourseError> {
    let log = nle_core::atem::parse_log(text, fps)?;
    let zero = Seconds::from_integer(0);
    let mut parts = Vec::new();
    let mut cameras: BTreeMap<u32, (u64, Seconds)> = BTreeMap::new();
    let mut cut_count = 0u64;
    let mut duration = zero;

    for session in &log.sessions {
        let part_start = seconds(session.start, fps)?;
        let last_cut = session
            .cuts
            .last()
            .map(|cut| cut.frames)
            .unwrap_or(session.start);
        let end_frames = session.end.unwrap_or(last_cut);
        let part_end = (end_frames > session.start)
            .then(|| seconds(end_frames, fps))
            .transpose()?;
        if let Some(end) = part_end {
            duration += end - part_start;
        }
        let mut cuts = Vec::with_capacity(session.cuts.len());
        for (index, cut) in session.cuts.iter().enumerate() {
            let next = session
                .cuts
                .get(index + 1)
                .map(|next| next.frames)
                .or(session.end)
                .unwrap_or(cut.frames);
            let at = seconds(cut.frames, fps)?;
            let on_air = if next > cut.frames {
                seconds(next - cut.frames, fps)?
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

fn seconds(frames: i64, fps: Seconds) -> Result<Seconds, CourseError> {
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
}
