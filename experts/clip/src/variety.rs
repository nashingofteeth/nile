//! The variety backstop: break long judge holds at transcript pauses.
//!
//! Port of clipgen's `varietySpans`: a hold over the threshold is divided into
//! pieces, and every other piece cuts to the next usable camera.

use std::collections::BTreeMap;

use nle_core::Seconds;

use crate::visual::PerCam;

/// Longest same-camera hold before the variety backstop cuts away.
pub const VARIETY_MAX_HOLD: f64 = 12.0;

/// Target length of one variety piece.
pub const VARIETY_PIECE: f64 = 8.0;

pub(crate) fn cam_usable(per_cam: &PerCam, cam: u32) -> bool {
    match per_cam.get(&cam) {
        None => true,
        Some(entry) => entry.luma >= 40.0 && entry.motion >= 0.1,
    }
}

pub(crate) fn cam_score(per_cam: &PerCam, cam: u32) -> f64 {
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

fn from_secs(value: f64) -> Seconds {
    Seconds::new((value * 1000.0).round() as i64, 1000)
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
pub(crate) fn variety_cutaways(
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
pub(crate) fn apply_cutaways(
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
