//! Headless cache pruning for the TUI-owned media caches.
//!
//! Keyframes, waveforms, thumbnails and filmstrips are extracted for the TUI,
//! but `nile cache prune` and `nile project ls` run headless and must sweep
//! them. Keeping the directory names and the `proxy::prune_at` call here lets
//! those modules be gated on `tui` instead of carrying `allow(dead_code)`.

use std::path::Path;
use std::time::{Duration, SystemTime};

use crate::proxy::{ProxyError, PruneReport};

fn prune_dir(
    project_path: &Path,
    name: &str,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    let dir = nle_core::state::cache_dir(project_path).join(name);
    crate::proxy::prune_at(&dir, max_age, SystemTime::now(), dry_run)
}

/// Prune cached keyframe lists.
pub(crate) fn prune_keyframes(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(project_path, "keyframes", max_age, dry_run)
}

/// Prune cached waveform peaks.
pub(crate) fn prune_waveforms(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(project_path, "wave", max_age, dry_run)
}

/// Prune cached thumbnails.
pub(crate) fn prune_thumbnails(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(project_path, "thumbs", max_age, dry_run)
}

/// Prune cached stills.
pub(crate) fn prune_stills(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(project_path, "still", max_age, dry_run)
}

/// Prune cached filmstrips.
pub(crate) fn prune_filmstrips(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(project_path, "filmstrip", max_age, dry_run)
}
