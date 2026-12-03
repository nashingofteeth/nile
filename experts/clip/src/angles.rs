//! Multi-angle planning over a media group.
//!
//! ATEM import records every camera as a `MediaGroup` part: group time is the
//! shared show clock and each part maps it to one asset's source time. A clip
//! window selected on one camera therefore maps to every other camera's file
//! time without a new sync pass. This module turns that window into alternating
//! camera spans; the planner compiles the spans into ordinary paste actions.
//!
//! This is the deterministic first slice, not clipgen's full visual planner:
//! it respects part boundaries, never invents a source outside a part, and
//! falls back to the single selected angle when no group has two cameras.

use std::collections::BTreeSet;

use nle_core::time::rational_ser;
use nle_core::{MediaGroup, Project, Seconds};
use serde::{Deserialize, Serialize};

use crate::candidate::Candidate;

/// One camera span, in source seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AngleSpan {
    /// Pooled asset the span reads.
    pub asset: u32,
    /// The asset's file name, for the plan payload.
    pub asset_name: String,
    /// Source start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Source end (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
}

/// Plan alternating camera spans for `candidate`, or none when unavailable.
pub fn plan_angles(project: &Project, candidate: &Candidate, hold: Seconds) -> Vec<AngleSpan> {
    if hold <= Seconds::from_integer(0) {
        return Vec::new();
    }
    let Some(group) = project.groups.iter().find(|group| {
        group
            .media_time(candidate.asset, &candidate.start)
            .is_some()
            && group.media_time(candidate.asset, &candidate.end).is_some()
    }) else {
        return Vec::new();
    };
    let (Some(group_start), Some(group_end)) = (
        group.media_time(candidate.asset, &candidate.start),
        group.media_time(candidate.asset, &candidate.end),
    ) else {
        return Vec::new();
    };
    if group_end <= group_start {
        return Vec::new();
    }
    let cameras: Vec<u32> = group
        .parts
        .iter()
        .map(|part| part.asset)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if cameras.len() < 2 {
        return Vec::new();
    }

    let mut spans = Vec::new();
    let mut at = group_start;
    let mut current = candidate.asset;
    while at < group_end {
        let available: Vec<u32> = group
            .parts
            .iter()
            .filter(|part| part.group_start <= at && part.group_end().is_some_and(|end| at < end))
            .map(|part| part.asset)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        if available.is_empty() {
            break;
        }
        if !available.contains(&current) {
            current = available[0];
        }
        let Some(part) = group.parts.iter().find(|part| {
            part.asset == current
                && part.group_start <= at
                && part.group_end().is_some_and(|end| at < end)
        }) else {
            break;
        };
        let Some(part_end) = part.group_end() else {
            break;
        };
        let end = (at + hold).min(group_end).min(part_end);
        if end <= at {
            break;
        }
        let Some(offset) = nle_core::time::checked_sub(&at, &part.group_start) else {
            break;
        };
        let file_start = part.file_start + offset;
        let file_end = file_start + (end - at);
        let asset_name = project
            .media
            .iter()
            .find(|asset| asset.id == current)
            .and_then(|asset| asset.path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("asset {current}"));
        spans.push(AngleSpan {
            asset: current,
            asset_name,
            start: file_start,
            end: file_end,
        });
        at = end;
        current = next_camera(&available, current);
    }
    if spans.len() < 2 {
        return Vec::new();
    }
    spans
}

fn next_camera(available: &[u32], current: u32) -> u32 {
    let Some(index) = available.iter().position(|camera| *camera == current) else {
        return available[0];
    };
    available[(index + 1) % available.len()]
}

/// The group that owns this candidate window, for tests and the plan brief.
pub fn group_for<'a>(project: &'a Project, candidate: &Candidate) -> Option<&'a MediaGroup> {
    project.groups.iter().find(|group| {
        group
            .media_time(candidate.asset, &candidate.start)
            .is_some()
            && group.media_time(candidate.asset, &candidate.end).is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::{Asset, MediaGroup, MediaPart, Project};

    fn asset(id: u32, name: &str) -> Asset {
        Asset {
            id,
            path: name.into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("60".into()),
                    ..RawFormat::default()
                },
            },
        }
    }

    fn part(asset: u32, group: i64, file: i64, duration: i64) -> MediaPart {
        MediaPart {
            asset,
            group_start: Seconds::from_integer(group),
            file_start: Seconds::from_integer(file),
            duration: Seconds::from_integer(duration),
        }
    }

    fn project() -> Project {
        let mut project = Project::new();
        project.media.push(asset(1, "cam_a.mp4"));
        project.media.push(asset(2, "cam_b.mp4"));
        project.groups.push(MediaGroup::new(
            1,
            "SHOW",
            vec![part(1, 0, 0, 30), part(2, 0, 10, 30)],
        ));
        project
    }

    fn candidate() -> Candidate {
        Candidate {
            source: crate::candidate::CandidateSource::Selection,
            asset: 1,
            asset_name: "cam_a.mp4".into(),
            start: Seconds::from_integer(0),
            end: Seconds::from_integer(20),
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        }
    }

    #[test]
    fn two_cameras_alternate_every_hold_and_map_file_times() {
        let spans = plan_angles(&project(), &candidate(), Seconds::from_integer(8));
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[0].asset, 1);
        assert_eq!(spans[0].start, Seconds::from_integer(0));
        assert_eq!(spans[0].end, Seconds::from_integer(8));
        assert_eq!(spans[1].asset, 2);
        assert_eq!(spans[1].start, Seconds::from_integer(18));
        assert_eq!(spans[1].end, Seconds::from_integer(26));
        assert_eq!(spans[2].asset, 1);
        assert_eq!(spans[2].start, Seconds::from_integer(16));
        assert_eq!(spans[2].end, Seconds::from_integer(20));
    }

    #[test]
    fn a_part_boundary_ends_the_span_early() {
        let mut project = project();
        project.groups[0].parts = vec![
            part(1, 0, 0, 10),
            part(1, 10, 10, 10),
            part(2, 0, 20, 10),
            part(2, 10, 30, 10),
        ];
        let mut candidate = candidate();
        candidate.end = Seconds::from_integer(15);
        let spans = plan_angles(&project, &candidate, Seconds::from_integer(20));
        assert_eq!(spans[0].end, Seconds::from_integer(10));
        assert_eq!(spans[1].asset, 2);
        assert_eq!(spans[1].start, Seconds::from_integer(30));
        assert_eq!(spans[1].end, Seconds::from_integer(35));
        assert_eq!(
            spans
                .iter()
                .map(|span| span.end - span.start)
                .sum::<Seconds>(),
            Seconds::from_integer(15)
        );
    }

    #[test]
    fn no_group_or_one_camera_falls_back_to_none() {
        let mut project = project();
        project.groups.clear();
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(8)).is_empty());
        project
            .groups
            .push(MediaGroup::new(1, "ONE", vec![part(1, 0, 0, 30)]));
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(8)).is_empty());
    }
}
