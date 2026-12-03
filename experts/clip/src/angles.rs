//! Multi-angle planning on the program timeline.
//!
//! ATEM import puts the on-air camera on the base video track and keeps every
//! camera in the pool. The program timeline is the shared sync index: a clip
//! at timeline `t` reads source `asset_in + (t - clip_start)`, so the origin
//! `clip_start - asset_in` is the session offset every camera shares. A
//! candidate window that lies inside one base clip therefore maps to the same
//! source window on every other show camera without a new sync pass.
//!
//! This is the deterministic first slice, not clipgen's visual planner: it
//! keeps each span inside a camera's asset, alternates by asset id, and falls
//! back to the single selected angle when the program has no second camera.

use nle_core::time::rational_ser;
use nle_core::timeline::{Segment, TrackKind};
use nle_core::{Project, Seconds};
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
///
/// The candidate must sit inside one base-track clip; that clip supplies the
/// session origin and therefore every camera's source at the same program
/// time. A camera is eligible when it has a picture and its media covers the
/// whole window.
pub fn plan_angles(project: &Project, candidate: &Candidate, hold: Seconds) -> Vec<AngleSpan> {
    if hold <= Seconds::from_integer(0) {
        return Vec::new();
    }
    let Some(track) = project
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
    else {
        return Vec::new();
    };
    let mut at = Seconds::from_integer(0);
    let mut mapped = None;
    for segment in &track.segments {
        if let Segment::Clip(clip) = segment
            && clip.asset == candidate.asset
            && clip.asset_in <= candidate.start
            && candidate.end <= clip.asset_out
        {
            let timeline_start = at + (candidate.start - clip.asset_in);
            mapped = Some((timeline_start, at - clip.asset_in));
        }
        at += segment.duration();
    }
    let Some((timeline_start, origin)) = mapped else {
        return Vec::new();
    };
    let timeline_end = timeline_start + (candidate.end - candidate.start);
    let source_start = timeline_start - origin;
    let source_end = timeline_end - origin;

    let cameras: Vec<u32> = project
        .media
        .iter()
        .map(|media| media.id)
        .filter(|asset| *asset != candidate.asset)
        .filter(|asset| {
            project
                .media
                .iter()
                .find(|media| media.id == *asset)
                .and_then(|media| media.video_size().zip(media.duration()))
                .is_some_and(|(size, duration)| {
                    size.0 > 0
                        && size.1 > 0
                        && source_start >= Seconds::from_integer(0)
                        && source_end <= duration
                })
        })
        .collect();
    if cameras.is_empty() {
        return Vec::new();
    }
    let order: Vec<u32> = std::iter::once(candidate.asset).chain(cameras).collect();
    let mut spans = Vec::new();
    let mut cursor = timeline_start;
    let mut index = 0;
    while cursor < timeline_end {
        let end = (cursor + hold).min(timeline_end);
        let asset = order[index % order.len()];
        let start = cursor - origin;
        let end = end - origin;
        let Some(media) = project.media.iter().find(|media| media.id == asset) else {
            break;
        };
        let Some(duration) = media.duration() else {
            break;
        };
        if start < Seconds::from_integer(0) || end > duration || end <= start {
            index += 1;
            continue;
        }
        let asset_name = media
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("asset {asset}"));
        spans.push(AngleSpan {
            asset,
            asset_name,
            start,
            end,
        });
        cursor += end - start;
        index += 1;
    }
    if spans.len() < 2 {
        return Vec::new();
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::Clip;
    use nle_core::{Asset, Project};

    fn asset(id: u32, name: &str, seconds: u32) -> Asset {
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
                    duration: Some(seconds.to_string()),
                    ..RawFormat::default()
                },
            },
        }
    }

    fn project() -> Project {
        let mut project = Project::new();
        project.media.push(asset(1, "cam_a.mp4", 60));
        project.media.push(asset(2, "cam_b.mp4", 60));
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(20),
            )));
        project
    }

    fn candidate() -> Candidate {
        Candidate {
            source: crate::candidate::CandidateSource::Selection,
            asset: 1,
            asset_name: "cam_a.mp4".into(),
            start: Seconds::from_integer(2),
            end: Seconds::from_integer(14),
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        }
    }

    #[test]
    fn two_cameras_alternate_every_hold_through_the_program_origin() {
        let project = project();
        assert!(project.media[1].video_size().is_some());
        assert_eq!(project.media[1].duration(), Some(Seconds::from_integer(60)));
        assert_eq!(project.timeline.tracks[0].segments.len(), 1);
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[0].asset, 1);
        assert_eq!(spans[0].start, Seconds::from_integer(2));
        assert_eq!(spans[0].end, Seconds::from_integer(6));
        assert_eq!(spans[1].asset, 2);
        assert_eq!(spans[1].start, Seconds::from_integer(6));
        assert_eq!(spans[1].end, Seconds::from_integer(10));
        assert_eq!(spans[2].asset, 1);
        assert_eq!(spans[2].start, Seconds::from_integer(10));
        assert_eq!(spans[2].end, Seconds::from_integer(14));
    }

    #[test]
    fn a_second_program_cut_supplies_the_same_origin() {
        let mut project = project();
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                2,
                2,
                Seconds::from_integer(10),
                Seconds::from_integer(20),
            )));
        let mut candidate = candidate();
        candidate.asset = 2;
        candidate.start = Seconds::from_integer(12);
        candidate.end = Seconds::from_integer(18);
        let spans = plan_angles(&project, &candidate, Seconds::from_integer(3));
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].asset, 2);
        assert_eq!(spans[0].start, Seconds::from_integer(12));
        assert_eq!(spans[1].asset, 1);
        assert_eq!(spans[1].start, Seconds::from_integer(15));
    }

    #[test]
    fn a_missing_second_camera_or_clip_falls_back_to_none() {
        let mut project = project();
        project.media.truncate(1);
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(4)).is_empty());
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .clear();
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(4)).is_empty());
    }
}
