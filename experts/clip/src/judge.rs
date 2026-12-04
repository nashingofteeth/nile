//! Visual-angle judge replies and span planning.
//!
//! The judge is a model (or a recorded fixture) that names cameras for a
//! candidate; this module normalizes its source spans onto the project's
//! camera assets and runs the variety backstop. The gaze/work/brightness
//! backstops and the live model call are not ported yet.

use std::collections::BTreeMap;
use std::path::Path;

use nle_core::{Project, Seconds};
use serde::Deserialize;

use crate::angles::{AngleSpan, session_part};
use crate::candidate::Candidate;
use crate::error::Error;
use crate::visual::PerCam;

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

fn camera_assets(
    project: &Project,
    origin: Option<Seconds>,
    candidate: &Candidate,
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
            if part.file_start > candidate.start
                || part.file_end().is_some_and(|end| end < candidate.end)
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

/// Longest same-camera hold before the variety backstop cuts away.
pub const VARIETY_MAX_HOLD: f64 = 12.0;

/// Target length of one variety piece.
pub const VARIETY_PIECE: f64 = 8.0;

fn cam_usable(per_cam: &PerCam, cam: u32) -> bool {
    match per_cam.get(&cam) {
        None => true,
        Some(entry) => entry.luma >= 40.0 && entry.motion >= 0.1,
    }
}

fn cam_score(per_cam: &PerCam, cam: u32) -> f64 {
    per_cam.get(&cam).map(|entry| entry.score).unwrap_or(0.0)
}

fn alternates(
    per_cam: &PerCam,
    cams: &BTreeMap<u32, u32>,
    current: u32,
    work_cams: &[u32; 2],
) -> Vec<u32> {
    let mut others: Vec<u32> = cams
        .keys()
        .copied()
        .filter(|cam| {
            *cam != current
                && cam_usable(per_cam, *cam)
                && (per_cam.is_empty() || per_cam.contains_key(cam))
        })
        .collect();
    let hands = |cam: u32| work_cams.contains(&cam);
    let current_hands = hands(current);
    others.sort_by(|left, right| {
        let key = |cam: u32| u8::from(current_hands && hands(cam));
        key(*left)
            .cmp(&key(*right))
            .then_with(|| cam_score(per_cam, *right).total_cmp(&cam_score(per_cam, *left)))
    });
    others
}

/// Snap a proposed cut to the nearest transcript pause within 1.5s.
fn pause_snap(words: &[nle_core::Word], at: f64) -> f64 {
    let mut best = at;
    let mut best_gap = 0.0;
    for pair in words.windows(2) {
        let end = nle_core::secs_f64(&pair[0].end);
        let next = nle_core::secs_f64(&pair[1].start);
        let gap = next - end;
        if gap > best_gap && (end - at).abs() <= 1.5 {
            best_gap = gap;
            best = (end + next) / 2.0;
        }
    }
    best
}

/// Cutaways that break long holds, alternating to usable cameras.
fn variety_cutaways(
    spans: &[(Seconds, Seconds, u32)],
    words: &[nle_core::Word],
    per_cam: &PerCam,
    cams: &BTreeMap<u32, u32>,
    work_cams: &[u32; 2],
    max_hold: f64,
) -> Vec<(Seconds, Seconds, u32)> {
    let mut out = Vec::new();
    for (start, end, asset) in spans {
        let duration = nle_core::secs_f64(end) - nle_core::secs_f64(start);
        if duration <= max_hold {
            continue;
        }
        let current = cams
            .iter()
            .find(|(_, candidate)| **candidate == *asset)
            .map(|(cam, _)| *cam)
            .unwrap_or(0);
        let alts = alternates(per_cam, cams, current, work_cams);
        if alts.is_empty() {
            continue;
        }
        let mut pieces = ((duration / VARIETY_PIECE).round() as usize).max(3);
        if pieces.is_multiple_of(2) {
            pieces += 1;
        }
        let mut bounds = vec![*start];
        for index in 1..pieces {
            let at = nle_core::secs_f64(start) + index as f64 * duration / pieces as f64;
            bounds.push(from_secs(pause_snap(words, at)));
        }
        bounds.push(*end);
        for index in (1..pieces).step_by(2) {
            let piece_start = bounds[index];
            let piece_end = bounds[index + 1];
            if nle_core::secs_f64(&piece_end) - nle_core::secs_f64(&piece_start) < 2.0 {
                continue;
            }
            let cam = alts[((index - 1) / 2) % alts.len()];
            let Some(asset) = cams.get(&cam) else {
                continue;
            };
            out.push((piece_start, piece_end, *asset));
        }
    }
    out
}

/// Carve the cutaways out of the judge spans.
fn apply_cutaways(
    mut spans: Vec<(Seconds, Seconds, u32)>,
    cutaways: &[(Seconds, Seconds, u32)],
) -> Vec<(Seconds, Seconds, u32)> {
    for (cut_start, cut_end, cut_asset) in cutaways {
        let mut next = Vec::new();
        for (start, end, asset) in spans {
            if *cut_end <= start || *cut_start >= end {
                next.push((start, end, asset));
                continue;
            }
            if start < *cut_start {
                next.push((start, *cut_start, asset));
            }
            if end > *cut_end {
                next.push((*cut_end, end, asset));
            }
        }
        next.push((*cut_start, *cut_end, *cut_asset));
        spans = next;
    }
    spans.sort_by_key(|item| item.0);
    spans
}

/// Turn a judge reply into angle spans with the deterministic default roles.
pub fn plan_judged_angles(
    project: &Project,
    candidate: &Candidate,
    reply: &JudgeReply,
    _hold: Seconds,
) -> Vec<AngleSpan> {
    plan_judged_angles_with(project, candidate, reply, &PerCam::new(), [2, 3])
}

/// Turn a judge reply into angle spans, including the variety backstop.
pub(crate) fn plan_judged_angles_with(
    project: &Project,
    candidate: &Candidate,
    reply: &JudgeReply,
    per_cam: &PerCam,
    work_cams: [u32; 2],
) -> Vec<AngleSpan> {
    let Some(fps) = project.fps else {
        return Vec::new();
    };
    let origin = session_part(project, candidate).map(|(origin, _)| origin);
    let cams = camera_assets(project, origin, candidate);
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
            &cams,
            &work_cams,
            VARIETY_MAX_HOLD,
        )
    };
    let filled = apply_cutaways(merged, &cutaways);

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
