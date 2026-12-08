//! Visual-angle judge replies and span planning.
//!
//! The judge is a model (or a recorded fixture) that names cameras for a
//! candidate; this module normalizes its source spans onto the project's
//! camera assets and runs the variety and per-frame backstops. A reply comes
//! from a recorded fixture or the live model call in `judge_live`.

use std::collections::BTreeMap;
use std::path::Path;

use nle_core::analysis::Word;
use nle_core::{Project, Seconds};
use serde::{Deserialize, Deserializer};

use crate::angles::{AngleSpan, session_part};
use crate::backstops::apply_backstops;
use crate::candidate::Candidate;
use crate::error::Error;
use crate::frames::FrameSet;
use crate::variety::{VARIETY_MAX_HOLD, apply_cutaways, variety_cutaways};
use crate::visual::PerCam;

/// Treat an explicit `null` like a missing field.
///
/// `#[serde(default)]` only covers absence; a model commonly writes
/// `"reason": null` or `"spans": null`, and one null must not discard the
/// whole reply.
fn null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de> + Default,
{
    Ok(Option::<T>::deserialize(deserializer)?.unwrap_or_default())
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
    #[serde(default, deserialize_with = "null_default")]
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
    #[serde(default, deserialize_with = "null_default")]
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
    #[serde(default, deserialize_with = "null_default")]
    pub reason: String,
    /// Free-form source spans.
    #[serde(default, deserialize_with = "null_default")]
    pub spans: Vec<JudgeSpan>,
    /// Live-segment choices.
    #[serde(default, deserialize_with = "null_default")]
    pub segments: Vec<JudgeSegment>,
    /// Signals the judge rejected.
    #[serde(default, deserialize_with = "null_default")]
    pub reject_flags: Vec<String>,
}

/// Shift a live judge reply's clip-relative spans onto source time.
///
/// The live prompt describes the sheet columns and the speech from the clip
/// start, so a well-behaved reply uses `0..duration`. Fixtures keep source
/// time and must not pass through here.
pub(crate) fn shift_relative_spans(reply: &mut JudgeReply, offset: Seconds) {
    let offset = nle_core::secs_f64(&offset);
    if offset <= 0.0 {
        return;
    }
    for span in &mut reply.spans {
        if let Some(start) = span.start {
            span.start = Some(start + offset);
        }
        if let Some(end) = span.end {
            span.end = Some(end + offset);
        }
    }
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

pub(crate) fn camera_assets(
    project: &Project,
    origin: Option<Seconds>,
    candidate: &Candidate,
    require_coverage: bool,
) -> BTreeMap<u32, u32> {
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
            if require_coverage
                && (part.file_start > candidate.start
                    || part.file_end().is_some_and(|end| end < candidate.end))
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

/// The full judge planner, including the per-frame backstops.
pub(crate) fn plan_judged_angles_full(
    project: &Project,
    candidate: &Candidate,
    reply: &JudgeReply,
    per_cam: &PerCam,
    work_cams: [u32; 2],
    frames: &FrameSet,
    face_cam: u32,
    allowed: &[u32],
    split_overhead: bool,
    material_view: bool,
) -> Vec<AngleSpan> {
    let Some(fps) = project.fps else {
        return Vec::new();
    };
    let origin = session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin, candidate, false);
    let covering = camera_assets(project, origin, candidate, true);
    let direct = |cam: u32| -> Option<u32> {
        if cam != 0 && !allowed.is_empty() && !allowed.contains(&cam) {
            return None;
        }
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
    let mut merged: Vec<(Seconds, Seconds, u32)> = Vec::new();
    for (start, end, asset) in filled {
        if let Some(last) = merged.last_mut()
            && last.2 == asset
            && nle_core::secs_f64(&last.1) >= nle_core::secs_f64(&start) - frame
        {
            last.1 = end;
            continue;
        }
        merged.push((start, end, asset));
    }
    let cutaways = if per_cam.is_empty() {
        Vec::new()
    } else {
        variety_cutaways(
            &merged,
            &candidate.words,
            per_cam,
            &covering,
            &work_cams,
            VARIETY_MAX_HOLD,
        )
    };
    let filled = apply_cutaways(merged, &cutaways);
    let filled = apply_backstops(filled, frames, &covering, per_cam, face_cam, work_cams);
    // A long overhead hold should not swallow a detailed beat: split it at
    // word pauses into close-up / overhead / close-up. This is deterministic
    // and only touches the configured overhead work camera.
    let filled = split_long_overhead(filled, split_overhead, &cams, work_cams, &candidate.words);
    let filled = if material_view {
        material_view_spans(filled, frames, &cams, work_cams)
    } else {
        filled
    };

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
    // Grid snapping can leave a one-frame interior gap; share boundaries so
    // consecutive spans meet exactly. The coverage check then only tolerates
    // the outer edges.
    let mut contiguous: Vec<AngleSpan> = Vec::new();
    let mut boundary = nle_core::grid_time(Some(&fps), nle_core::secs_f64(&candidate.start));
    for mut span in spans {
        span.start = boundary;
        if span.end <= span.start {
            continue;
        }
        boundary = span.end;
        contiguous.push(span);
    }
    let spans = contiguous;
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

/// Index of the sampled plan that agrees most with the other samples.
///
/// Repeated judge calls are noisy; the medoid keeps a representative plan
/// instead of the first call or a best-of-N outlier. Agreement is the total
/// same-camera, same-time duration between two span sets.
pub(crate) fn medoid_index(variants: &[Vec<AngleSpan>]) -> usize {
    let score = |index: usize| -> f64 {
        variants
            .iter()
            .enumerate()
            .filter(|(other, _)| *other != index)
            .map(|(_, other)| agreement(&variants[index], other))
            .sum()
    };
    (0..variants.len())
        .max_by(|left, right| score(*left).total_cmp(&score(*right)))
        .unwrap_or(0)
}

fn agreement(left: &[AngleSpan], right: &[AngleSpan]) -> f64 {
    let mut total = 0.0;
    for first in left {
        for second in right {
            if first.asset != second.asset {
                continue;
            }
            let start = nle_core::secs_f64(&first.start).max(nle_core::secs_f64(&second.start));
            let end = nle_core::secs_f64(&first.end).min(nle_core::secs_f64(&second.end));
            if end > start {
                total += end - start;
            }
        }
    }
    total
}

/// Keep the judge's cut rhythm, but pick the work view that shows the most
/// material in each span.
///
/// The live judge reads a small contact sheet and tends to favour the tight
/// close-up; the per-frame CV rows know which work camera actually frames the
/// largest material area at that time. Only the two work cameras are re-picked,
/// so speaker/wide cutaways survive untouched.
fn material_view_spans(
    spans: Vec<(Seconds, Seconds, u32)>,
    frames: &FrameSet,
    cams: &BTreeMap<u32, u32>,
    work_cams: [u32; 2],
) -> Vec<(Seconds, Seconds, u32)> {
    if frames.is_empty() {
        return spans;
    }
    let work_assets: Vec<u32> = work_cams
        .iter()
        .filter_map(|cam| cams.get(cam).copied())
        .collect();
    let mean_material = |cam: u32, start: Seconds, end: Seconds| -> Option<f64> {
        let rows = frames.get(&cam)?;
        let (mut sum, mut count) = (0.0, 0u32);
        for row in rows {
            let Some(t) = row.t else { continue };
            if t < nle_core::secs_f64(&start) || t >= nle_core::secs_f64(&end) {
                continue;
            }
            if let Some(point) = &row.material {
                sum += point.frac.unwrap_or(0.0);
                count += 1;
            }
        }
        (count >= 2).then(|| sum / f64::from(count))
    };
    spans
        .into_iter()
        .map(|(start, end, asset)| {
            if !work_assets.contains(&asset) {
                return (start, end, asset);
            }
            let best = work_cams
                .iter()
                .filter_map(|cam| mean_material(*cam, start, end).map(|score| (score, *cam)))
                .max_by(|a, b| a.0.total_cmp(&b.0));
            match best {
                Some((score, cam)) if score > 0.0 => match cams.get(&cam) {
                    Some(asset_id) => (start, end, *asset_id),
                    None => (start, end, asset),
                },
                _ => (start, end, asset),
            }
        })
        .collect()
}

/// Split a long overhead hold at word pauses: close-up, overhead, close-up.
///
/// The judge can hold the overhead camera across a detailed beat; the
/// reference cut alternates back to the close-up. Splitting is deterministic,
/// bounded to `work_cams[0]` (overhead), and leaves everything else alone.
fn split_long_overhead(
    spans: Vec<(Seconds, Seconds, u32)>,
    enabled: bool,
    cams: &BTreeMap<u32, u32>,
    work_cams: [u32; 2],
    words: &[Word],
) -> Vec<(Seconds, Seconds, u32)> {
    if !enabled {
        return spans;
    }
    let (Some(&overhead), Some(&closeup)) = (cams.get(&work_cams[0]), cams.get(&work_cams[1]))
    else {
        return spans;
    };
    if overhead == closeup {
        return spans;
    }
    let min_hold = Seconds::from_integer(8);
    let min_gap = Seconds::new(3, 2);
    let mut out: Vec<(Seconds, Seconds, u32)> = Vec::with_capacity(spans.len());
    for (start, end, asset) in spans {
        if asset != overhead || end - start <= min_hold {
            out.push((start, end, asset));
            continue;
        }
        let total = end - start;
        let first = nearest_word(words, start + total / Seconds::from_integer(3));
        let second = nearest_word(
            words,
            start + total * Seconds::from_integer(2) / Seconds::from_integer(3),
        );
        let (Some(first), Some(second)) = (first, second) else {
            out.push((start, end, asset));
            continue;
        };
        if first <= start + min_gap || second <= first + min_gap || end <= second + min_gap {
            out.push((start, end, asset));
            continue;
        }
        out.push((start, first, closeup));
        out.push((first, second, overhead));
        out.push((second, end, closeup));
    }
    out
}

/// The nearest word start/end boundary, for a pause-aligned split.
fn nearest_word(words: &[Word], target: Seconds) -> Option<Seconds> {
    let target = nle_core::secs_f64(&target);
    words
        .iter()
        .flat_map(|word| [word.start, word.end])
        .min_by(|left, right| {
            (nle_core::secs_f64(left) - target)
                .abs()
                .total_cmp(&(nle_core::secs_f64(right) - target).abs())
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::angles::plan_angles;
    use crate::candidate::{Candidate, CandidateSource};
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::{Clip, Segment, TrackKind};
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
            source: CandidateSource::Selection,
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
        let spans = crate::plan::plan_judged_angles(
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
        let spans = crate::plan::plan_judged_angles(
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
        let spans = crate::plan::plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[(2.0, 6.0, 99)], None),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
        let spans = crate::plan::plan_judged_angles(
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
        let spans = crate::plan::plan_judged_angles(
            &project,
            &candidate(),
            &judge(&[(2.0, 14.0, 2)], None),
            Seconds::from_integer(4),
        );
        assert!(spans.is_empty(), "{spans:?}");
        let spans = crate::plan::plan_judged_angles(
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
        short.end = Seconds::new(251, 50);
        let spans = crate::plan::plan_judged_angles(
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
        assert_eq!(spans[0].end, Seconds::from_integer(5), "{spans:?}");
    }

    #[test]
    fn an_interior_snap_gap_is_closed() {
        let mut project = fixture();
        project.media[1].probe.format.duration = Some("5.02".into());
        let spans = crate::plan::plan_judged_angles(
            &project,
            &candidate(),
            &judge(&[(2.0, 5.02, 2), (5.02, 14.0, 1)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].end, spans[1].start, "{spans:?}");
        let covered = nle_core::secs_f64(&(spans[1].end - spans[0].start));
        assert!(
            (covered - nle_core::secs_f64(&(candidate().end - candidate().start))).abs() < 1e-9,
            "{spans:?}"
        );
    }

    #[test]
    fn an_off_grid_candidate_start_stays_on_the_frame_grid() {
        let project = fixture();
        let mut off_grid = candidate();
        off_grid.start = Seconds::new(202, 100);
        let spans = crate::plan::plan_judged_angles(
            &project,
            &off_grid,
            &judge(&[(2.02, 14.0, 1)], None),
            Seconds::from_integer(4),
        );
        assert!(!spans.is_empty(), "{spans:?}");
        let fps = nle_core::secs_f64(&project.fps.expect("fps"));
        for span in spans {
            let frames = nle_core::secs_f64(&span.start) * fps;
            assert!(
                (frames - frames.round()).abs() < 1e-9,
                "span start is not frame-aligned: {frames}"
            );
        }
    }

    fn long_candidate() -> Candidate {
        let mut candidate = candidate();
        candidate.end = Seconds::from_integer(20);
        candidate.words = (0..20)
            .map(|second| nle_core::Word {
                text: format!("w{second}"),
                start: Seconds::from_integer(second),
                end: Seconds::new(second * 10 + 5, 10),
            })
            .collect();
        candidate
    }

    fn cams() -> std::collections::BTreeMap<u32, crate::visual::CamScore> {
        std::collections::BTreeMap::from([
            (
                1,
                crate::visual::CamScore {
                    score: 0.4,
                    sharp: 300.0,
                    luma: 100.0,
                    frames_with_face: 0,
                    frames: 10,
                    motion: 1.0,
                },
            ),
            (
                2,
                crate::visual::CamScore {
                    score: 0.8,
                    sharp: 300.0,
                    luma: 100.0,
                    frames_with_face: 0,
                    frames: 10,
                    motion: 1.0,
                },
            ),
            (
                3,
                crate::visual::CamScore {
                    score: 0.6,
                    sharp: 300.0,
                    luma: 100.0,
                    frames_with_face: 0,
                    frames: 10,
                    motion: 1.0,
                },
            ),
        ])
    }

    #[test]
    fn variety_breaks_a_long_hold_on_a_usable_alternate() {
        let spans = crate::plan::plan_judged_angles_with(
            &fixture(),
            &long_candidate(),
            &judge(&[(2.0, 20.0, 1)], None),
            &cams(),
            [2, 3],
        );
        assert!(spans.len() > 1, "{spans:?}");
        assert!(
            spans.iter().any(|span| span.asset == 2),
            "no cutaway: {spans:?}"
        );
    }

    #[test]
    fn variety_skips_a_short_hold_and_unusable_alternates() {
        let short = crate::plan::plan_judged_angles(
            &fixture(),
            &candidate(),
            &judge(&[(2.0, 14.0, 1)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(short.len(), 1, "{short:?}");
        let unusable = std::collections::BTreeMap::from([(
            2,
            crate::visual::CamScore {
                score: 0.8,
                sharp: 0.0,
                luma: 0.0,
                frames_with_face: 0,
                frames: 10,
                motion: 0.0,
            },
        )]);
        let spans = crate::plan::plan_judged_angles_with(
            &fixture(),
            &long_candidate(),
            &judge(&[(2.0, 20.0, 1)], None),
            &unusable,
            [2, 3],
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
    }

    fn words_until(end: i64) -> Vec<nle_core::Word> {
        (0..end)
            .map(|second| nle_core::Word {
                text: format!("w{second}"),
                start: Seconds::from_integer(second),
                end: Seconds::new(second * 10 + 5, 10),
            })
            .collect()
    }

    fn three_cam_fixture() -> Project {
        let mut project = fixture();
        project.media.push(asset(3, "cam_c.mp4", 60));
        project
            .groups
            .push(MediaGroup::new(3, "CAM 3", vec![part(3, 0, 0, 60)]));
        project
    }

    fn long_span_candidate(end: i64) -> Candidate {
        let mut candidate = candidate();
        candidate.end = Seconds::from_integer(end);
        candidate.words = words_until(end);
        candidate
    }

    #[test]
    fn variety_treats_adjacent_same_camera_spans_as_one_hold() {
        let spans = crate::plan::plan_judged_angles_with(
            &fixture(),
            &long_candidate(),
            &judge(&[(2.0, 11.0, 1), (11.0, 20.0, 1)], None),
            &cams(),
            [2, 3],
        );
        assert!(spans.len() > 1, "{spans:?}");
        assert!(spans.iter().any(|span| span.asset == 2), "{spans:?}");
    }

    #[test]
    fn no_per_cam_keeps_the_judge_spans_whole() {
        let spans = crate::plan::plan_judged_angles(
            &fixture(),
            &long_candidate(),
            &judge(&[(2.0, 20.0, 1)], None),
            Seconds::from_integer(20),
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
    }

    #[test]
    fn variety_alternates_across_two_cameras() {
        let spans = crate::plan::plan_judged_angles_with(
            &three_cam_fixture(),
            &long_span_candidate(47),
            &judge(&[(2.0, 47.0, 1)], None),
            &cams(),
            [2, 3],
        );
        let cuts: Vec<u32> = spans
            .iter()
            .filter(|span| span.asset != 1)
            .map(|span| span.asset)
            .collect();
        assert_eq!(cuts, vec![2, 3, 2], "{spans:?}");
    }

    #[test]
    fn variety_skips_unscored_cameras() {
        let mut per_cam = cams();
        per_cam.remove(&3);
        let spans = crate::plan::plan_judged_angles_with(
            &three_cam_fixture(),
            &long_span_candidate(47),
            &judge(&[(2.0, 47.0, 1)], None),
            &per_cam,
            [2, 3],
        );
        assert!(!spans.iter().any(|span| span.asset == 3), "{spans:?}");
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
            moments: Vec::new(),
            words: Vec::new(),
            score: 1,
            rationale: "test".into(),
        };
        let spans = crate::plan::plan_judged_angles(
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

    #[test]
    fn a_partial_camera_still_serves_its_judged_span() {
        let mut project = fixture();
        project.groups[1].parts[0] = part(2, 0, 0, 6);
        let spans = crate::plan::plan_judged_angles(
            &project,
            &candidate(),
            &judge(&[(2.0, 6.0, 2), (6.0, 14.0, 1)], None),
            Seconds::from_integer(4),
        );
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(spans[0].asset, 2, "{spans:?}");
        assert_eq!(spans[0].end, Seconds::from_integer(6), "{spans:?}");
        assert_eq!(spans[1].asset, 1, "{spans:?}");
    }

    #[test]
    fn variety_prefers_non_work_cameras_when_leaving_a_work_shot() {
        let spans = crate::plan::plan_judged_angles_with(
            &three_cam_fixture(),
            &long_span_candidate(47),
            &judge(&[(2.0, 47.0, 3)], None),
            &cams(),
            [2, 3],
        );
        let assets: Vec<u32> = spans.iter().map(|span| span.asset).collect();
        assert_eq!(assets, vec![3, 1, 3, 2, 3, 1, 3], "{spans:?}");
    }

    #[test]
    fn variety_skips_a_camera_that_does_not_cover_the_candidate() {
        let mut project = three_cam_fixture();
        project.groups[2].parts[0] = part(3, 0, 0, 6);
        let spans = crate::plan::plan_judged_angles_with(
            &project,
            &long_span_candidate(47),
            &judge(&[(2.0, 47.0, 1)], None),
            &cams(),
            [2, 3],
        );
        assert!(
            !spans.iter().any(|span| span.asset == 3),
            "a 6s camera must not become a cutaway: {spans:?}"
        );
    }

    #[test]
    fn a_long_overhead_hold_splits_at_word_pauses() {
        let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
        let words = vec![
            Word {
                text: "fold".into(),
                start: Seconds::new(139, 10),
                end: Seconds::new(141, 10),
            },
            Word {
                text: "stack".into(),
                start: Seconds::new(199, 10),
                end: Seconds::new(201, 10),
            },
        ];
        let spans = split_long_overhead(
            vec![(Seconds::from_integer(10), Seconds::from_integer(26), 4)],
            true,
            &cams,
            [2, 3],
            &words,
        );
        assert_eq!(spans.len(), 3, "{spans:?}");
        assert_eq!(spans[0].2, 6, "close-up first");
        assert_eq!(spans[1].2, 4, "overhead in the middle");
        assert_eq!(spans[2].2, 6, "close-up last");
    }

    #[test]
    fn material_view_keeps_the_judge_cuts_but_picks_the_larger_work_region() {
        let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
        let frame = |cam: u32, t: f64, frac: f64| crate::frames::Frame {
            cam: Some(cam),
            t: Some(t),
            material: Some(crate::frames::Point {
                x: Some(0.5),
                y: Some(0.5),
                frac: Some(frac),
            }),
            ..crate::frames::Frame::default()
        };
        let mut frames = FrameSet::new();
        // The judge chose the close-up (asset 6); the overhead (asset 4)
        // frames more material in this span, so the work view should flip.
        frames.insert(2, vec![frame(2, 1.0, 0.08), frame(2, 2.0, 0.08)]);
        frames.insert(3, vec![frame(3, 1.0, 0.03), frame(3, 2.0, 0.03)]);
        let spans = material_view_spans(
            vec![
                (Seconds::from_integer(0), Seconds::from_integer(4), 6),
                // A speaker/wide span (asset 1) is never re-picked.
                (Seconds::from_integer(4), Seconds::from_integer(6), 1),
            ],
            &frames,
            &cams,
            [2, 3],
        );
        assert_eq!(spans[0].2, 4, "the view with more material wins");
        assert_eq!(spans[1].2, 1, "wide shots keep the judge's camera");
    }

    #[test]
    fn a_disabled_split_keeps_the_overhead_hold() {
        let cams = BTreeMap::from([(1, 1), (2, 4), (3, 6)]);
        let words = vec![
            Word {
                text: "fold".into(),
                start: Seconds::new(139, 10),
                end: Seconds::new(141, 10),
            },
            Word {
                text: "stack".into(),
                start: Seconds::new(199, 10),
                end: Seconds::new(201, 10),
            },
        ];
        let spans = split_long_overhead(
            vec![(Seconds::from_integer(10), Seconds::from_integer(26), 4)],
            false,
            &cams,
            [2, 3],
            &words,
        );
        assert_eq!(spans.len(), 1, "{spans:?}");
        assert_eq!(spans[0].2, 4, "the overhead hold survives");
    }

    #[test]
    fn the_medoid_ignores_a_single_outlier() {
        let span = |asset: u32, start: i64, end: i64| AngleSpan {
            asset,
            asset_name: format!("cam{asset}.mp4"),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
        };
        let consensus = vec![span(2, 0, 10), span(3, 10, 20)];
        let outlier = vec![span(1, 0, 20)];
        let variants = vec![consensus.clone(), consensus, outlier];
        // The two consensus samples tie; either is a valid medoid.
        assert!(matches!(medoid_index(&variants), 0 | 1));
    }
}
