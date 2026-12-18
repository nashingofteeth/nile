//! Retention: which terminal job records a prune pass removes.

use super::{BatchId, JobRecord};

/// Seconds in a retention day (`--older-than`). A day is a calendar day of
/// 86 400 seconds; job timestamps are epoch seconds, so age is wall-clock.
pub const DAY_SECS: u64 = 86_400;

/// Which terminal jobs a retention pass removes, oldest first.
///
/// Retention order is the time a job **finished**, or its creation time for a
/// record that never started, with the id as the tiebreak (ids are monotonic,
/// so equal timestamps keep submission order). The newest `keep` terminal jobs
/// are always retained; beyond those, `older_than_days` (when set) further
/// requires the same timestamp to be older than `now - days`, so a fresh job
/// is never pruned just because `keep` is small. Queued and running jobs are
/// not candidates at all.
pub fn prune_plan(
    jobs: &[JobRecord],
    keep: usize,
    older_than_days: Option<u64>,
    now: u64,
) -> Vec<u64> {
    prune_plan_in_batch(jobs, keep, older_than_days, now, None)
}

/// [`prune_plan`] restricted to one batch: only jobs whose batch matches are
/// eligible, and `keep` counts within that group.
pub fn prune_plan_in_batch(
    jobs: &[JobRecord],
    keep: usize,
    older_than_days: Option<u64>,
    now: u64,
    batch: Option<&BatchId>,
) -> Vec<u64> {
    let mut terminal: Vec<&JobRecord> = jobs
        .iter()
        .filter(|job| {
            job.state.is_terminal() && batch.is_none_or(|id| job.batch.as_ref() == Some(id))
        })
        .collect();
    terminal.sort_by_key(|job| {
        (
            std::cmp::Reverse(retention_time(job)),
            std::cmp::Reverse(job.id),
        )
    });
    let cutoff = older_than_days.map(|days| now.saturating_sub(days.saturating_mul(DAY_SECS)));
    terminal
        .into_iter()
        .skip(keep)
        .filter(|job| cutoff.is_none_or(|cutoff| retention_time(job) < cutoff))
        // The plan is oldest first: the natural order to report deletions.
        .rev()
        .map(|job| job.id)
        .collect()
}

/// The timestamp a job is aged by: its finish if it ran, else its creation.
fn retention_time(job: &JobRecord) -> u64 {
    job.finished_at.unwrap_or(job.created_at)
}
