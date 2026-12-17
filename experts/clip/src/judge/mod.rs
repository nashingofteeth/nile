//! Visual-angle judge replies and span planning.
//!
//! The judge is a model (or a recorded fixture) that names cameras for a
//! candidate; this module normalizes its source spans onto the project's
//! camera assets and runs the variety and per-frame backstops. A reply comes
//! from a recorded fixture or the live model call in `judge_live`.

pub(crate) mod backstops;
pub(crate) mod cv;
pub(crate) mod judge_live;
pub(crate) mod review;
pub(crate) mod visual;

use std::collections::BTreeMap;
use std::path::Path;

use nle_core::analysis::Word;
use nle_core::{Project, Seconds};
use serde::{Deserialize, Deserializer};

use self::backstops::apply_backstops;
use self::visual::PerCam;
use crate::angles::{AngleSpan, session_part};
use crate::candidate::Candidate;
use crate::error::Error;
use crate::frames::FrameSet;
use crate::variety::{VARIETY_MAX_HOLD, apply_cutaways, variety_cutaways};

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

#[allow(clippy::too_many_arguments)]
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
    speech: &[(Seconds, Seconds)],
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
    let filled = apply_backstops(filled, frames, &cams, per_cam, face_cam, work_cams, speech);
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
#[path = "judge_tests.rs"]
mod tests;
