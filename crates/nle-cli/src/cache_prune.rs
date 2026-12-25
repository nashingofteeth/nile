//! Headless cache pruning for the TUI-owned media caches.
//!
//! Keyframes, waveforms, thumbnails, filmstrips, stills and perception sheets
//! are caches, and `nile cache prune` (`:cache prune`) runs headless and must
//! sweep them. The cache directory names live here and the TUI modules use
//! these helpers, so a rename cannot leave the sweep pointing at an orphan
//! directory. Keeping the names and the `proxy::prune_at` call here also lets
//! those modules be gated on `tui` instead of carrying `allow(dead_code)`.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::proxy::{ProxyError, PruneReport};

fn cache_subdir(project_path: &Path, name: &str) -> PathBuf {
    nle_store::state::cache_dir(project_path).join(name)
}

/// The keyframe-list cache directory.
pub(crate) fn keyframes_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "keyframes")
}

/// The waveform-peaks cache directory.
pub(crate) fn waveforms_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "wave")
}

/// The thumbnail cache directory.
pub(crate) fn thumbnails_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "thumbs")
}

/// The still cache directory.
pub(crate) fn stills_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "still")
}

/// The filmstrip cache directory.
pub(crate) fn filmstrips_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "filmstrip")
}

/// The perception contact-sheet cache directory.
pub(crate) fn perception_dir(project_path: &Path) -> PathBuf {
    cache_subdir(project_path, "perception")
}

fn prune_dir(dir: &Path, max_age: Duration, dry_run: bool) -> Result<PruneReport, ProxyError> {
    crate::proxy::prune_at(dir, max_age, SystemTime::now(), dry_run)
}

/// Prune cached keyframe lists.
pub(crate) fn prune_keyframes(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&keyframes_dir(project_path), max_age, dry_run)
}

/// Prune cached waveform peaks.
pub(crate) fn prune_waveforms(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&waveforms_dir(project_path), max_age, dry_run)
}

/// Prune cached thumbnails.
pub(crate) fn prune_thumbnails(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&thumbnails_dir(project_path), max_age, dry_run)
}

/// Prune cached stills.
pub(crate) fn prune_stills(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&stills_dir(project_path), max_age, dry_run)
}

/// Prune cached filmstrips.
pub(crate) fn prune_filmstrips(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&filmstrips_dir(project_path), max_age, dry_run)
}

/// Prune cached perception sheets (bounded, disposable contact-sheet PPMs).
pub(crate) fn prune_perception(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_dir(&perception_dir(project_path), max_age, dry_run)
}

#[cfg(test)]
mod tests {
    use super::*;

    type DirFn = fn(&Path) -> PathBuf;
    type PruneFn = fn(&Path, Duration, bool) -> Result<PruneReport, ProxyError>;

    #[test]
    fn every_cache_prune_sweeps_the_same_directory_its_module_writes_to() {
        let targets: [(&str, DirFn, PruneFn); 6] = [
            ("keyframes", keyframes_dir, prune_keyframes),
            ("wave", waveforms_dir, prune_waveforms),
            ("thumbs", thumbnails_dir, prune_thumbnails),
            ("still", stills_dir, prune_stills),
            ("filmstrip", filmstrips_dir, prune_filmstrips),
            ("perception", perception_dir, prune_perception),
        ];
        for (name, dir, prune) in targets {
            let project = tempfile::tempdir().unwrap();
            let project_path = project.path().join("nile.json");
            std::fs::create_dir_all(dir(&project_path)).unwrap();
            let stale = dir(&project_path).join("deadbeef.json");
            std::fs::write(&stale, b"x").unwrap();
            let old = SystemTime::now() - Duration::from_secs(3600);
            let file = std::fs::File::options().write(true).open(&stale).unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(old))
                .unwrap();

            let report = prune(&project_path, Duration::ZERO, false).unwrap();
            assert_eq!(report.removed, 1, "{name}: {report:?}");
            assert!(!stale.exists(), "{name}: the stale entry is gone");
        }
    }

    #[test]
    fn a_fresh_cache_entry_is_kept() {
        let project = tempfile::tempdir().unwrap();
        let project_path = project.path().join("nile.json");
        std::fs::create_dir_all(thumbnails_dir(&project_path)).unwrap();
        let fresh = thumbnails_dir(&project_path).join("deadbeef.rgb");
        std::fs::write(&fresh, b"x").unwrap();

        let report = prune_thumbnails(&project_path, Duration::from_secs(3600), false).unwrap();
        assert_eq!(report.kept, 1, "{report:?}");
        assert!(fresh.exists());
    }
}
