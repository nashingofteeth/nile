//! Candidate window adjustment from timing/cutoff corrections.

use nle_core::{Project, secs_f64};

use super::{Corrections, Cutoff, sequence_applies};
use crate::candidate::Candidate;

/// Apply start/end trims to the candidate window, never below one frame.
pub fn adjust_candidate(project: &Project, candidate: &mut Candidate, corrections: &Corrections) {
    let active = (!project.sequences.is_empty()).then(|| project.active_id());
    let candidate_start = secs_f64(&candidate.start);
    let candidate_end = secs_f64(&candidate.end);
    // A derived sequence's note may target a previous sentence just before
    // the chosen window; clamp that reach so another clip on the same asset
    // cannot pull this candidate.
    let near_candidate =
        |value: f64| value >= candidate_start - 15.0 && value <= candidate_end + 15.0;
    let specific = corrections.windows.iter().find(|window| {
        window.sequence.is_some()
            && sequence_applies(project, active, window.sequence)
            && window.asset.is_none_or(|asset| asset == candidate.asset)
            && window
                .start
                .into_iter()
                .chain(window.end)
                .any(near_candidate)
    });
    let global = corrections
        .windows
        .iter()
        .find(|window| window.sequence.is_none());
    let window = specific
        .or(global)
        .filter(|window| window.asset.is_none_or(|asset| asset == candidate.asset));
    let cutoffs: Vec<&Cutoff> = corrections
        .cutoffs
        .iter()
        .filter(|cutoff| {
            cutoff.asset.is_none_or(|asset| asset == candidate.asset)
                && sequence_applies(project, active, cutoff.sequence)
                && near_candidate(cutoff.at)
        })
        .collect();
    if window.is_none() && cutoffs.is_empty() {
        return;
    }
    let Some(fps) = project.fps else {
        return;
    };
    let mut start = secs_f64(&candidate.start);
    let mut end = secs_f64(&candidate.end);
    if let Some(window) = window
        && let Some(value) = window.start
        && value < end
    {
        start = value.max(0.0);
    }
    for cutoff in cutoffs {
        if let Some(word) = candidate
            .words
            .iter()
            .filter(|word| secs_f64(&word.start) <= cutoff.at + 0.05)
            .max_by(|left, right| secs_f64(&left.end).total_cmp(&secs_f64(&right.end)))
        {
            let target = secs_f64(&word.end);
            if target > end {
                end = target;
            }
        }
    }
    if let Some(window) = window
        && let Some(value) = window.end
        && value > start
        && value < end
    {
        end = value;
    }
    if let Some(duration) = project
        .media
        .iter()
        .find(|media| media.id == candidate.asset)
        .and_then(|media| media.duration())
    {
        end = end.min(secs_f64(&duration));
    }
    let start = nle_core::grid_time(Some(&fps), start);
    let end = nle_core::grid_time(Some(&fps), end);
    let Some(frame) = nle_core::frames_to_seconds(1, fps) else {
        return;
    };
    if end > start && end - start >= frame {
        candidate.start = start;
        candidate.end = end;
        candidate
            .words
            .retain(|word| word.end > start && word.start < end);
        candidate.refresh_rationale();
    }
}
