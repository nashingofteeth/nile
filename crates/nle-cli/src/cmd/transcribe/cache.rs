//! Transcribe-cache pruning: flat cache entries plus the crash temp shapes.

use std::path::Path;
use std::time::{Duration, SystemTime};

use anyhow::Result;

use super::transcribe_cache_dir;

/// Prune old sidecar work (the 16 kHz proxy, its JSONL and the turns marker)
/// plus the staging temp files a killed run leaves behind. Everything here is
/// derived and re-created on demand, so age is the only criterion.
pub(crate) fn prune(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport> {
    let dir = transcribe_cache_dir(project_path);
    let now = SystemTime::now();
    let mut report = crate::proxy::prune_at(&dir, max_age, now, dry_run)?;
    prune_temps(&dir, max_age, now, dry_run, &mut report)?;
    Ok(report)
}

/// A killed sidecar leaves a `NamedTempFile` (`.wav-….tmp`) or a staging
/// directory (`.transcribe-…`). `prune_at` only understands flat cache entries,
/// so sweep these two shapes here — the same idea as the analysis sampler's
/// `staging/<pid>-<seq>/` sweep.
fn prune_temps(
    dir: &Path,
    max_age: Duration,
    now: SystemTime,
    dry_run: bool,
    report: &mut crate::proxy::PruneReport,
) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_transcribe_temp(name) {
            continue;
        }
        // Never follow a link out of the cache; a link is not our temp.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let bytes = if meta.file_type().is_dir() {
            dir_size(&entry.path())
        } else {
            meta.len()
        };
        let age = meta
            .modified()
            .ok()
            .and_then(|modified| now.duration_since(modified).ok())
            .unwrap_or_default();
        if age <= max_age {
            report.kept += 1;
            report.kept_bytes += bytes;
            continue;
        }
        if !dry_run {
            let removed = if meta.file_type().is_dir() {
                std::fs::remove_dir_all(entry.path())
            } else {
                std::fs::remove_file(entry.path())
            };
            if removed.is_err() {
                report.failed += 1;
                continue;
            }
        }
        report.removed += 1;
        report.bytes += bytes;
    }
    Ok(())
}

/// Exactly the two crash shapes `tempfile` leaves in this cache.
fn is_transcribe_temp(name: &str) -> bool {
    let wav = name
        .strip_prefix(".wav-")
        .and_then(|rest| rest.strip_suffix(".tmp"))
        .is_some_and(|stem| !stem.is_empty());
    let stage = name
        .strip_prefix(".transcribe-")
        .is_some_and(|rest| !rest.is_empty());
    wav || stage
}

/// Bytes in one staging directory, plain files only (never through a link).
fn dir_size(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    entries
        .flatten()
        .filter_map(|entry| {
            let meta = std::fs::symlink_metadata(entry.path()).ok()?;
            meta.file_type().is_file().then_some(meta.len())
        })
        .sum()
}
