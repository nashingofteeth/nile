//! Multi-angle planning on the program timeline.
//!
//! ATEM import puts the on-air camera on the base video track and keeps every
//! camera in the pool. The program timeline is the shared sync index: a clip
//! at timeline `t` reads source `asset_in + (t - clip_start)`, so the origin
//! `clip_start - asset_in` is the session offset every camera shares. A
//! candidate window that lies inside one base clip therefore maps to the same
//! source window on every other show camera without a new sync pass. When the
//! candidate's media group has a part, that part's offset pins the session;
//! group-less EDL/OTIO projects fall back to every pooled camera.
//!
//! This is the deterministic first slice, not clipgen's visual planner: it
//! keeps each span inside a camera's asset, alternates by asset id, and falls
//! back to the single selected angle when the program has no second camera.

use std::collections::BTreeSet;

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

/// Angle spans that follow the live program cut inside every composite moment.
///
/// A composite is planned from the switched program timeline, not one ISO:
/// each moment is walked over the base track, and the camera that was live is
/// kept. Gaps in the program (graphics/stills) fall back to the candidate's
/// own camera over the same source window. Adjacent spans on one asset merge.
pub fn program_angles(project: &Project, candidate: &Candidate) -> Vec<AngleSpan> {
    let Some(fps) = project.fps else {
        return Vec::new();
    };
    let Some(track) = project
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
    else {
        return Vec::new();
    };
    let offset = show_offset(project, candidate.asset).unwrap_or(Seconds::from_integer(0));
    let mut spans: Vec<AngleSpan> = Vec::new();
    for (start, end) in candidate.spans() {
        let show_start = start + offset;
        let show_end = end + offset;
        let mut cursor = show_start;
        let mut at = Seconds::from_integer(0);
        for segment in &track.segments {
            let segment_start = at;
            let segment_end = at + segment.duration();
            at = segment_end;
            if segment_end <= cursor || segment_start >= show_end {
                continue;
            }
            let from = segment_start.max(cursor);
            let to = segment_end.min(show_end);
            if to <= from {
                continue;
            }
            match segment {
                Segment::Clip(clip) => {
                    let span_start = clip.source_at(from - segment_start);
                    let span_end = clip.source_at(to - segment_start);
                    push_angle(project, &mut spans, clip.asset, span_start, span_end);
                }
                Segment::Gap(_) | Segment::Transition(_) => {
                    push_angle(
                        project,
                        &mut spans,
                        candidate.asset,
                        from - offset,
                        to - offset,
                    );
                }
            }
            cursor = to;
            if cursor >= show_end {
                break;
            }
        }
        if cursor < show_end {
            push_angle(
                project,
                &mut spans,
                candidate.asset,
                cursor - offset,
                show_end - offset,
            );
        }
    }
    spans
        .into_iter()
        .filter_map(|mut span| {
            span.start = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&span.start));
            span.end = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&span.end));
            (span.end > span.start).then_some(span)
        })
        .collect()
}

fn push_angle(
    project: &Project,
    spans: &mut Vec<AngleSpan>,
    asset: u32,
    start: Seconds,
    end: Seconds,
) {
    if end <= start {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.asset == asset
        && last.end == start
    {
        last.end = end;
        return;
    }
    spans.push(AngleSpan {
        asset,
        asset_name: project
            .media
            .iter()
            .find(|media| media.id == asset)
            .and_then(|media| media.path.file_name())
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("asset {asset}")),
        start,
        end,
    });
}

/// Plan alternating camera spans for `candidate`, or none when unavailable.
///
/// The candidate must sit inside one base-track clip at 1×. When a media
/// group part contains its source window, that part pins the session origin
/// and only cameras from the same session are eligible; a group-less project
/// falls back to the base clip's origin and every pooled camera that covers
/// the window. Span boundaries are snapped to the sequence frame grid, which
/// keeps every paste on a frame and prevents split fragments.
pub fn plan_angles(project: &Project, candidate: &Candidate, hold: Seconds) -> Vec<AngleSpan> {
    if hold <= Seconds::from_integer(0) {
        return Vec::new();
    }
    let Some(fps) = project.fps else {
        return Vec::new();
    };
    let Some(track) = project
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
    else {
        return Vec::new();
    };
    let mut at = Seconds::from_integer(0);
    let mut base = None;
    for segment in &track.segments {
        if let Segment::Clip(clip) = segment
            && clip.asset == candidate.asset
            && clip.asset_in <= candidate.start
            && candidate.end <= clip.asset_out
        {
            base = Some((clip, at));
            break;
        }
        at += segment.duration();
    }
    let Some((base, base_at)) = base else {
        return Vec::new();
    };
    if base.speed != Seconds::from_integer(1) {
        return Vec::new();
    }
    let session = session_part(project, candidate);
    let (origin, raw_start) = match session {
        Some((origin, part)) => {
            let Some(offset) = nle_core::time::checked_sub(&candidate.start, &part.file_start)
            else {
                return Vec::new();
            };
            (origin, part.group_start + offset)
        }
        None => (
            base_at - base.asset_in,
            base_at + (candidate.start - base.asset_in),
        ),
    };
    let group_start = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&raw_start));
    let group_end = nle_core::grid_time(
        Some(&fps),
        nle_core::secs_f64(&(raw_start + (candidate.end - candidate.start))),
    );
    if group_end <= group_start {
        return Vec::new();
    }

    // ATEM imports carry a part per camera/session; an EDL/OTIO project has
    // none, so the base clip's origin indexes every pooled camera instead.
    let mut parts: Vec<nle_core::MediaPart> = Vec::new();
    for group in &project.groups {
        for part in &group.parts {
            let Some(part_origin) =
                nle_core::time::checked_sub(&part.group_start, &part.file_start)
            else {
                continue;
            };
            if part_origin == origin {
                parts.push(part.clone());
            }
        }
    }
    parts.retain(|part| {
        project
            .media
            .iter()
            .find(|media| media.id == part.asset)
            .and_then(|media| media.video_size())
            .is_some_and(|size| size.0 > 0 && size.1 > 0)
    });
    if parts.is_empty() {
        for media in &project.media {
            let Some(size) = media.video_size() else {
                continue;
            };
            let Some(duration) = media.duration() else {
                continue;
            };
            if size.0 == 0 || size.1 == 0 {
                continue;
            }
            parts.push(nle_core::MediaPart {
                asset: media.id,
                group_start: origin,
                file_start: Seconds::from_integer(0),
                duration,
            });
        }
    }
    // A camera must cover the whole selected window; a short stray file is
    // not an angle, and an unusable part must not collapse the plan.
    parts.retain(|part| {
        let Some(media) = project.media.iter().find(|media| media.id == part.asset) else {
            return false;
        };
        let Some(size) = media.video_size() else {
            return false;
        };
        let Some(duration) = media.duration() else {
            return false;
        };
        let Some(offset) = nle_core::time::checked_sub(&group_start, &part.group_start) else {
            return false;
        };
        let start = part.file_start + offset;
        let end = start + (group_end - group_start);
        size.0 > 0 && size.1 > 0 && start >= Seconds::from_integer(0) && end <= duration
    });
    parts.sort_by_key(|part| part.asset);
    let assets: BTreeSet<u32> = parts.iter().map(|part| part.asset).collect();
    if assets.len() < 2 || !assets.contains(&candidate.asset) {
        return Vec::new();
    }

    let order: Vec<u32> = assets.into_iter().collect();
    let mut spans = Vec::new();
    let mut cursor = group_start;
    let mut index = order
        .iter()
        .position(|asset| *asset == candidate.asset)
        .unwrap_or(0);
    let asset = |id: u32| project.media.iter().find(|media| media.id == id);
    while cursor < group_end {
        let wanted = order[index % order.len()];
        let Some(media) = asset(wanted) else {
            return Vec::new();
        };
        let Some(duration) = media.duration() else {
            return Vec::new();
        };
        // A part's origin fixes the session offset even when the camera was
        // off air at this instant; extrapolate its file time from the part.
        let mut best: Option<(&nle_core::MediaPart, Seconds)> = None;
        for part in parts.iter().filter(|part| part.asset == wanted) {
            let Some(start_offset) = nle_core::time::checked_sub(&cursor, &part.group_start) else {
                continue;
            };
            let start = part.file_start + start_offset;
            if start < Seconds::from_integer(0) || start >= duration {
                continue;
            }
            let max_end = part.group_start + (duration - part.file_start);
            if max_end <= cursor {
                continue;
            }
            if best.is_none_or(|(_, current)| max_end > current) {
                best = Some((part, max_end));
            }
        }
        let Some((part, max_end)) = best else {
            return Vec::new();
        };
        let end = nle_core::grid_time(
            Some(&fps),
            nle_core::secs_f64(&(cursor + hold).min(group_end).min(max_end)),
        );
        if end <= cursor {
            return Vec::new();
        }
        let Some(start_offset) = nle_core::time::checked_sub(&cursor, &part.group_start) else {
            return Vec::new();
        };
        let start = part.file_start + start_offset;
        let end_source = start + (end - cursor);
        let asset_name = media
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| format!("asset {wanted}"));
        spans.push(AngleSpan {
            asset: wanted,
            asset_name,
            start,
            end: end_source,
        });
        cursor = end;
        index += 1;
    }
    if spans.len() < 2 {
        return Vec::new();
    }
    spans
}

/// The group/part that contains the candidate's source window.
pub(crate) fn session_part<'a>(
    project: &'a Project,
    candidate: &Candidate,
) -> Option<(Seconds, &'a nle_core::MediaPart)> {
    for group in &project.groups {
        for part in &group.parts {
            if part.asset != candidate.asset {
                continue;
            }
            if part.file_start <= candidate.start
                && part.file_end().is_some_and(|end| candidate.end <= end)
            {
                let origin = nle_core::time::checked_sub(&part.group_start, &part.file_start)?;
                return Some((origin, part));
            }
        }
    }
    None
}

/// The show-timeline offset (`show - file`) for a candidate's asset, or
/// `None` when it cannot be mapped.
///
/// One asset is one continuous recording: a later ATEM part starts at zero in
/// its own file but sits later in the show, so every part must agree. A
/// candidate may also sit in an off-air gap with no containing part, which is
/// why the offset comes from the asset's parts rather than [`session_part`].
/// A group-less EDL/OTIO program has no parts: the base clip's origin
/// (`clip_start - asset_in`) is the session offset, exactly as
/// [`plan_angles`] models it.
pub(crate) fn show_offset(project: &Project, asset: u32) -> Option<Seconds> {
    if !project.groups.is_empty() {
        return match asset_part_offsets(project, asset).as_slice() {
            [offset] => Some(*offset),
            _ => None,
        };
    }
    base_origin(project)
}

/// The session offset (`clip_start - asset_in`) shared by a group-less
/// program's base clips, or `None` when they disagree.
///
/// The program timeline is the show clock; every camera in one session maps
/// with the same origin, so all base clips must agree. A candidate need not
/// lie inside a base clip (an edited base can cut away from it), but an empty
/// or reordered base track cannot be mapped safely.
fn base_origin(project: &Project) -> Option<Seconds> {
    let track = project
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)?;
    let mut at = Seconds::from_integer(0);
    let mut origins: Vec<Seconds> = Vec::new();
    for segment in &track.segments {
        if let Segment::Clip(clip) = segment {
            if clip.speed != Seconds::from_integer(1) {
                // A retimed base makes show time a piecewise function of file
                // time; there is no single session shift to apply.
                return None;
            }
            let origin = at - clip.asset_in;
            if !origins.contains(&origin) {
                origins.push(origin);
            }
        }
        at += segment.duration();
    }
    match origins.as_slice() {
        [origin] => Some(*origin),
        _ => None,
    }
}

/// Distinct show-timeline offsets across one asset's parts.
pub(crate) fn asset_part_offsets(project: &Project, asset: u32) -> Vec<Seconds> {
    let mut offsets = Vec::new();
    for part in project
        .groups
        .iter()
        .flat_map(|group| &group.parts)
        .filter(|part| part.asset == asset)
    {
        let offset = part.group_start - part.file_start;
        if !offsets.contains(&offset) {
            offsets.push(offset);
        }
    }
    offsets
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::Clip;
    use nle_core::{Asset, MediaGroup, MediaPart, Project};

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

    fn audio_asset(id: u32, name: &str, seconds: u32) -> Asset {
        Asset {
            id,
            path: name.into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("audio".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some(seconds.to_string()),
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

    fn fixture() -> Project {
        let mut project = Project::new();
        project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
        project.media.push(asset(1, "cam_a.mp4", 60));
        project.media.push(asset(2, "cam_b.mp4", 60));
        project
            .groups
            .push(MediaGroup::new(1, "CAM 1", vec![part(1, 0, 0, 60)]));
        project
            .groups
            .push(MediaGroup::new(2, "CAM 2", vec![part(2, 0, 0, 60)]));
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
            moments: Vec::new(),
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        }
    }

    #[test]
    fn a_composite_follows_the_live_cut_inside_each_moment() {
        let mut project = fixture();
        project.active_sequence_mut().timeline.tracks[0].segments = vec![
            Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(10),
            )),
            Segment::Clip(Clip::new(
                2,
                2,
                Seconds::from_integer(10),
                Seconds::from_integer(20),
            )),
        ];
        let mut candidate = candidate();
        candidate.start = Seconds::from_integer(1);
        candidate.end = Seconds::from_integer(15);
        candidate.moments = vec![
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(1),
                end: Seconds::from_integer(5),
            },
            crate::candidate::CandidateMoment {
                start: Seconds::from_integer(11),
                end: Seconds::from_integer(15),
            },
        ];
        let spans = program_angles(&project, &candidate);
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(
            (spans[0].asset, spans[0].start, spans[0].end),
            (1, Seconds::from_integer(1), Seconds::from_integer(5))
        );
        assert_eq!(
            (spans[1].asset, spans[1].start, spans[1].end),
            (2, Seconds::from_integer(11), Seconds::from_integer(15))
        );
    }

    #[test]
    fn two_cameras_alternate_every_hold_through_the_session_part() {
        let spans = plan_angles(&fixture(), &candidate(), Seconds::from_integer(4));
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
    fn the_program_cut_supplies_the_session_origin() {
        let mut project = fixture();
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                2,
                2,
                Seconds::from_integer(20),
                Seconds::from_integer(30),
            )));
        let mut candidate = candidate();
        candidate.asset = 2;
        candidate.start = Seconds::from_integer(22);
        candidate.end = Seconds::from_integer(28);
        let spans = plan_angles(&project, &candidate, Seconds::from_integer(3));
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].asset, 2);
        assert_eq!(spans[0].start, Seconds::from_integer(22));
        assert_eq!(spans[1].asset, 1);
        assert_eq!(spans[1].start, Seconds::from_integer(25));
    }

    #[test]
    fn a_leading_gap_shifts_the_group_less_base_origin() {
        let mut project = Project::new();
        project.media.push(asset(1, "cam_a.mp4", 60));
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        project.active_sequence_mut().timeline.tracks[0].segments = vec![
            Segment::Gap(nle_core::timeline::Gap {
                duration: Seconds::from_integer(5),
            }),
            Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(2),
                Seconds::from_integer(4),
            )),
        ];
        let mut candidate = candidate();
        candidate.start = Seconds::from_integer(5);
        candidate.end = Seconds::from_integer(7);
        assert_eq!(
            show_offset(&project, candidate.asset),
            Some(Seconds::from_integer(3)),
            "the clip at show 5 with asset_in 2 shifts by 3, not -2"
        );
    }

    #[test]
    fn a_mixed_speed_group_less_base_is_unmappable() {
        let mut project = Project::new();
        project.media.push(asset(1, "cam_a.mp4", 60));
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        let mut retimed = Clip::new(1, 1, Seconds::from_integer(0), Seconds::from_integer(4));
        retimed.speed = Seconds::from_integer(2);
        project.active_sequence_mut().timeline.tracks[0].segments = vec![
            Segment::Clip(retimed),
            Segment::Clip(Clip::new(
                2,
                1,
                Seconds::from_integer(10),
                Seconds::from_integer(12),
            )),
        ];
        let mut candidate = candidate();
        candidate.start = Seconds::from_integer(10);
        candidate.end = Seconds::from_integer(12);
        assert_eq!(
            show_offset(&project, candidate.asset),
            None,
            "a retimed base has no single session shift"
        );
    }

    #[test]
    fn only_the_same_session_part_is_eligible() {
        let mut project = fixture();
        project.media.push(asset(3, "cam_a_02.mp4", 60));
        project.media.push(asset(4, "cam_b_02.mp4", 60));
        project
            .groups
            .push(MediaGroup::new(3, "CAM 1 part 2", vec![part(3, 20, 0, 60)]));
        project
            .groups
            .push(MediaGroup::new(4, "CAM 2 part 2", vec![part(4, 20, 0, 60)]));
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert!(
            spans.iter().all(|span| span.asset == 1 || span.asset == 2),
            "a later part must not leak into an earlier program window: {spans:?}"
        );
    }

    #[test]
    fn a_group_less_program_uses_the_pool_cameras() {
        let mut project = fixture();
        project.groups.clear();
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[1].asset, 2);

        project.media.push(asset(3, "sting.mp4", 1));
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert!(
            spans.iter().all(|span| span.asset != 3),
            "a short stray asset is not an angle: {spans:?}"
        );
    }

    #[test]
    fn an_audio_group_does_not_suppress_the_pool_fallback() {
        let mut project = fixture();
        project.groups.clear();
        project.media.push(audio_asset(3, "mic.m4a", 60));
        project
            .groups
            .push(MediaGroup::new(3, "MIC", vec![part(3, 0, 0, 60)]));
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert!(spans.iter().all(|span| span.asset == 1 || span.asset == 2));
    }

    #[test]
    fn a_leader_gap_does_not_admit_a_later_recording_part() {
        let mut project = fixture();
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .insert(
                0,
                Segment::Gap(nle_core::timeline::Gap {
                    duration: Seconds::from_integer(1),
                }),
            );
        project.media.push(asset(3, "cam_a_02.mp4", 60));
        project.media.push(asset(4, "cam_b_02.mp4", 60));
        project
            .groups
            .push(MediaGroup::new(3, "CAM 1 part 2", vec![part(3, 20, 0, 60)]));
        project
            .groups
            .push(MediaGroup::new(4, "CAM 2 part 2", vec![part(4, 20, 0, 60)]));
        let spans = plan_angles(&project, &candidate(), Seconds::from_integer(4));
        assert!(
            spans.iter().all(|span| span.asset == 1 || span.asset == 2),
            "a shifted program timeline must still use the candidate part: {spans:?}"
        );
    }

    #[test]
    fn a_missing_second_camera_a_cut_or_a_retime_falls_back_to_none() {
        let mut project = fixture();
        project.groups.truncate(1);
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(4)).is_empty());

        let mut project = fixture();
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .clear();
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(4)).is_empty());

        let mut project = fixture();
        if let Segment::Clip(clip) =
            &mut project.active_sequence_mut().timeline.tracks[0].segments[0]
        {
            clip.speed = Seconds::from_integer(2);
        }
        assert!(plan_angles(&project, &candidate(), Seconds::from_integer(4)).is_empty());
    }

    #[test]
    fn spans_land_on_the_sequence_frame_grid() {
        let project = fixture();
        let spans = plan_angles(&project, &candidate(), Seconds::new(14, 100));
        let fps = project.fps.expect("fps");
        assert!(!spans.is_empty());
        for span in spans {
            let frames = nle_core::secs_f64(&(span.end - span.start)) * nle_core::secs_f64(&fps);
            assert!(
                (frames - frames.round()).abs() < 1e-9,
                "span is not frame-aligned: {frames}"
            );
        }
    }
}
