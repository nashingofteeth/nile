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

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use nle_core::time::rational_ser;
use nle_core::timeline::{Segment, TrackKind};
use nle_core::{Project, Seconds};
use serde::{Deserialize, Serialize};

use crate::candidate::Candidate;
use crate::error::Error;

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
fn session_part<'a>(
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

/// One judge span, in source seconds.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct JudgeSpan {
    /// Source start.
    #[serde(default)]
    pub start: Option<f64>,
    /// Source end (exclusive).
    #[serde(default)]
    pub end: Option<f64>,
    /// Camera number.
    #[serde(default)]
    pub cam: Option<u32>,
    /// Why this span.
    #[serde(default)]
    pub reason: String,
}

/// One live-segment choice, keyed by the judge's segment index.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct JudgeSegment {
    /// Zero-based live segment index.
    #[serde(default)]
    pub index: Option<usize>,
    /// Camera number.
    #[serde(default)]
    pub cam: Option<u32>,
    /// Why this segment.
    #[serde(default)]
    pub reason: String,
}

/// The visual angle judge's reply (fixture or model).
#[derive(Debug, Clone, Default, Deserialize)]
pub struct JudgeReply {
    /// Advisory whole-clip camera.
    #[serde(default)]
    pub best_cam: Option<u32>,
    /// Confidence 0..1.
    #[serde(default)]
    pub confidence: Option<f64>,
    /// One-line rationale.
    #[serde(default)]
    pub reason: String,
    /// Free-form source spans.
    #[serde(default)]
    pub spans: Vec<JudgeSpan>,
    /// Live-segment choices.
    #[serde(default)]
    pub segments: Vec<JudgeSegment>,
    /// Signals the judge rejected.
    #[serde(default)]
    pub reject_flags: Vec<String>,
}

/// Read a judge reply fixture.
pub fn read_judge_reply(path: &Path) -> Result<JudgeReply, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let reply: JudgeReply = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    if reply.spans.is_empty() && reply.best_cam.is_none() && !reply.segments.is_empty() {
        return Err(Error::Invalid(
            "judge reply has only segments; the fixture planner needs spans or best_cam".into(),
        ));
    }
    Ok(reply)
}

fn from_secs(value: f64) -> Seconds {
    Seconds::new((value * 1000.0).round() as i64, 1000)
}

/// The camera number encoded in a group name (`CAM 3`, `shoot/CAM 3`).
fn group_camera(name: &str) -> Option<u32> {
    let upper = name.to_ascii_uppercase();
    upper.rsplit_once("CAM ")?.1.trim().parse().ok()
}

fn camera_assets(project: &Project, origin: Option<Seconds>) -> BTreeMap<u32, u32> {
    let mut out = BTreeMap::new();
    for group in &project.groups {
        let Some(number) = group_camera(&group.name) else {
            continue;
        };
        for part in &group.parts {
            if let Some(origin) = origin
                && nle_core::time::checked_sub(&part.group_start, &part.file_start) != Some(origin)
            {
                continue;
            }
            if project
                .media
                .iter()
                .find(|media| media.id == part.asset)
                .and_then(|media| media.video_size())
                .is_some_and(|size| size.0 > 0 && size.1 > 0)
            {
                out.entry(number).or_insert(part.asset);
                break;
            }
        }
    }
    out
}

fn asset_name(project: &Project, asset: u32) -> String {
    project
        .media
        .iter()
        .find(|media| media.id == asset)
        .and_then(|media| media.path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("asset {asset}"))
}

/// Turn a judge reply into angle spans, clamped to the candidate window.
///
/// Spans are source seconds; a gap is filled with the previous camera and a
/// span outside the window is clipped. Unknown cameras are dropped; when the
/// reply has no usable spans, `best_cam` becomes one whole-window span when
/// the asset covers it. The result is frame-snapped and adjacent same-camera
/// spans are merged. A plan that cannot cover the whole candidate (short
/// asset, unresolved gap) is empty so the caller falls back to the
/// deterministic planner. No deterministic backstop (gaze/work/variety) runs
/// yet.
pub fn plan_judged_angles(
    project: &Project,
    candidate: &Candidate,
    reply: &JudgeReply,
    _hold: Seconds,
) -> Vec<AngleSpan> {
    let Some(fps) = project.fps else {
        return Vec::new();
    };
    let origin = session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin);
    let direct = |cam: u32| -> Option<u32> {
        if cam == 0 {
            Some(candidate.asset)
        } else {
            cams.get(&cam).copied()
        }
    };
    let mut raw: Vec<(Seconds, Seconds, u32)> = Vec::new();
    for span in &reply.spans {
        let (Some(start), Some(end), Some(cam)) = (span.start, span.end, span.cam) else {
            continue;
        };
        let Some(asset) = direct(cam) else {
            continue;
        };
        let Some(duration) = project
            .media
            .iter()
            .find(|media| media.id == asset)
            .and_then(|media| media.duration())
        else {
            continue;
        };
        let start = from_secs(start).max(candidate.start).min(duration);
        let end = from_secs(end).min(candidate.end).min(duration);
        if end <= start {
            continue;
        }
        raw.push((start, end, asset));
    }
    if raw.is_empty()
        && let Some(asset) = reply.best_cam.and_then(direct)
    {
        raw.push((candidate.start, candidate.end, asset));
    }
    if raw.is_empty() {
        return Vec::new();
    }
    raw.sort_by_key(|item| item.0);

    // Fill gaps with the previous camera; the first gap uses the first span.
    let mut filled: Vec<(Seconds, Seconds, u32)> = Vec::new();
    let mut cursor = candidate.start;
    let mut previous = None;
    for (start, end, asset) in raw {
        if start > cursor {
            filled.push((cursor, start, previous.unwrap_or(asset)));
        }
        let start = start.max(cursor);
        if end > start {
            filled.push((start, end, asset));
            cursor = end;
            previous = Some(asset);
        }
    }
    if cursor < candidate.end
        && let Some(asset) = previous
    {
        filled.push((cursor, candidate.end, asset));
    }

    let frame = 1.0 / nle_core::secs_f64(&fps);
    let mut spans: Vec<AngleSpan> = Vec::new();
    for (start, end, asset) in filled {
        let start = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&start));
        let end = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&end));
        let Some(duration) = project
            .media
            .iter()
            .find(|media| media.id == asset)
            .and_then(|media| media.duration())
        else {
            continue;
        };
        let end = if end > duration {
            // The media length is rarely on the frame grid; step back to the
            // last whole frame at or before it.
            nle_core::grid_time(Some(&fps), nle_core::secs_f64(&duration) - frame)
        } else {
            end
        };
        if end <= start {
            continue;
        }
        if let Some(last) = spans.last_mut()
            && last.asset == asset
            && nle_core::secs_f64(&last.end) >= nle_core::secs_f64(&start) - frame
        {
            last.end = end;
            continue;
        }
        spans.push(AngleSpan {
            asset,
            asset_name: asset_name(project, asset),
            start,
            end,
        });
    }
    if spans.is_empty() {
        return Vec::new();
    }
    // A partial angle plan would paste a shorter program; fall back instead.
    let tolerance = frame + 1e-6;
    let mut cursor = candidate.start;
    for span in &spans {
        if (nle_core::secs_f64(&span.start) - nle_core::secs_f64(&cursor)).abs() > tolerance {
            return Vec::new();
        }
        cursor = span.end;
    }
    if (nle_core::secs_f64(&cursor) - nle_core::secs_f64(&candidate.end)).abs() > tolerance {
        return Vec::new();
    }
    spans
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
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        }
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

    fn judge(spans: &[(f64, f64, u32)], best_cam: Option<u32>) -> JudgeReply {
        JudgeReply {
            best_cam,
            spans: spans
                .iter()
                .map(|(start, end, cam)| JudgeSpan {
                    start: Some(*start),
                    end: Some(*end),
                    cam: Some(*cam),
                    reason: String::new(),
                })
                .collect(),
            ..JudgeReply::default()
        }
    }

    #[test]
    fn judge_spans_clip_fill_and_merge() {
        let spans = plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[(0.0, 4.0, 2), (6.0, 10.0, 1), (10.0, 16.0, 2)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[0].asset, 2);
        assert_eq!(spans[0].start, Seconds::from_integer(2));
        assert_eq!(spans[0].end, Seconds::from_integer(6));
        assert_eq!(spans[1].asset, 1);
        assert_eq!(spans[1].start, Seconds::from_integer(6));
        assert_eq!(spans[1].end, Seconds::from_integer(10));
        assert_eq!(spans[2].asset, 2);
        assert_eq!(spans[2].start, Seconds::from_integer(10));
        assert_eq!(spans[2].end, Seconds::from_integer(14));
    }

    #[test]
    fn best_cam_becomes_one_whole_window_span() {
        let spans = plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[], Some(2)),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 1);
        assert_eq!(spans[0].asset, 2);
        assert_eq!(spans[0].start, Seconds::from_integer(2));
        assert_eq!(spans[0].end, Seconds::from_integer(14));
    }

    #[test]
    fn unknown_cameras_and_empty_replies_fall_back() {
        let spans = plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[(2.0, 6.0, 99)], None),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
        let spans = plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[], None),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn a_judge_reply_fixture_reads() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("judge.json");
        std::fs::write(
            &path,
            r#"{"best_cam":3,"confidence":0.62,"reason":"hands",
                "spans":[{"start":265.608,"end":272.048,"cam":3,"reason":"work"}]}"#,
        )
        .expect("judge");
        let reply = read_judge_reply(&path).expect("reply");
        assert_eq!(reply.best_cam, Some(3));
        assert_eq!(reply.spans.len(), 1);
        assert_eq!(reply.spans[0].cam, Some(3));
    }

    #[test]
    fn a_segments_only_reply_is_refused() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("segments.json");
        std::fs::write(&path, r#"{"segments":[{"index":0,"cam":1}]}"#).expect("segments");
        let error = read_judge_reply(&path).expect_err("segments only");
        assert!(error.to_string().contains("segments"), "{error}");
    }

    #[test]
    fn a_short_camera_falls_back_instead_of_truncating() {
        let mut project = fixture();
        project.media[1] = asset(2, "cam_b.mp4", 5);
        let spans = plan_judged_angles(
            &project,
            &candidate(),
            &judge(&[(2.0, 14.0, 2)], None),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
        let spans = plan_judged_angles(
            &project,
            &candidate(),
            &judge(&[], Some(2)),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
    }

    #[test]
    fn a_short_camera_still_lands_on_the_frame_grid() {
        let mut project = fixture();
        project.media[1].probe.format.duration = Some("5.02".into());
        let mut short = candidate();
        short.end = Seconds::from_integer(5);
        let spans = plan_judged_angles(
            &project,
            &short,
            &judge(&[(2.0, 5.02, 2)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
        let frames = nle_core::secs_f64(&(spans[0].end - spans[0].start))
            * nle_core::secs_f64(&project.fps.expect("fps"));
        assert!(
            (frames - frames.round()).abs() < 1e-9,
            "span is not frame-aligned: {frames}"
        );
        assert!(spans[0].end <= Seconds::new(251, 50), "{spans:?}");
    }

    #[test]
    fn an_appended_session_resolves_its_own_camera_parts() {
        let mut project = Project::new();
        project.active_sequence_mut().fps = Some(Seconds::from_integer(30));
        for (id, name) in [(1, "a"), (2, "b"), (3, "c"), (4, "d")] {
            project.media.push(asset(id, name, 60));
        }
        project
            .groups
            .push(MediaGroup::new(1, "CAM 1", vec![part(1, 0, 0, 20)]));
        project
            .groups
            .push(MediaGroup::new(2, "CAM 2", vec![part(2, 0, 0, 20)]));
        project
            .groups
            .push(MediaGroup::new(3, "CAM 1", vec![part(3, 20, 0, 60)]));
        project
            .groups
            .push(MediaGroup::new(4, "CAM 2", vec![part(4, 20, 0, 60)]));
        let candidate = Candidate {
            source: crate::candidate::CandidateSource::Selection,
            asset: 3,
            asset_name: "c".into(),
            start: Seconds::from_integer(22),
            end: Seconds::from_integer(28),
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        };
        let spans = plan_judged_angles(
            &project,
            &candidate,
            &judge(&[(22.0, 28.0, 2)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].asset, 4, "{spans:?}");
    }

    #[test]
    fn a_judge_fixture_with_no_usable_spans_falls_back() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("judge.json");
        std::fs::write(&path, r#"{"spans":[{"start":2,"end":6,"cam":99}]}"#).expect("judge");
        let options = crate::candidate::SelectOptions {
            angles: true,
            angle_fixture: Some(path),
            ..crate::candidate::SelectOptions::default()
        };
        let planned =
            crate::plan::planned_angles(&fixture(), &candidate(), &options).expect("plan");
        let fallback = plan_angles(&fixture(), &candidate(), options.angle_hold);
        assert_eq!(planned, fallback);
    }
}
