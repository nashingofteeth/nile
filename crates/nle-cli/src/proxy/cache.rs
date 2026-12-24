use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime};

use super::{ProxyError, proxy_cache_dir};

/// What one prune pass found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct PruneReport {
    /// Entries deleted (with `dry_run`, that *would* be).
    pub removed: usize,
    /// Bytes freed by those entries.
    pub bytes: u64,
    /// Entries young enough to keep.
    pub kept: usize,
    /// Bytes they occupy.
    pub kept_bytes: u64,
    /// Entries the sweep could not remove (permissions, a vanished file).
    /// Counted rather than fatal: one unreadable entry must not abort the
    /// rest.
    pub failed: usize,
}

impl PruneReport {
    /// `removed 3 proxy renders (12.4 MB), kept 5 (230.1 MB)` — the line the
    /// CLI prints and the TUI's notice shows.
    #[cfg(test)]
    pub fn summary(&self, dry_run: bool) -> String {
        self.summary_named(dry_run, "proxy render")
    }

    /// The report line, with a caller-chosen noun.
    pub fn summary_named(&self, dry_run: bool, noun: &str) -> String {
        let mut s = format!(
            "{} {} {noun}{} ({}), kept {} ({})",
            if dry_run { "would remove" } else { "removed" },
            self.removed,
            if self.removed == 1 { "" } else { "s" },
            human_bytes(self.bytes),
            self.kept,
            human_bytes(self.kept_bytes),
        );
        if self.failed > 0 {
            s.push_str(&format!(", {} could not be removed", self.failed));
        }
        s
    }
}

fn human_bytes(bytes: u64) -> String {
    let mb = bytes as f64 / (1024.0 * 1024.0);
    if mb >= 1.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{:.0} KB", bytes as f64 / 1024.0)
    }
}

/// Delete proxy renders older than `max_age` from the real cache directory.
/// Explicit only — nothing calls this on a timer or on project open.
pub fn prune(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    prune_at(
        &proxy_cache_dir(project_path),
        max_age,
        SystemTime::now(),
        dry_run,
    )
}

/// The sweep itself, with the directory and the clock injected so tests can
/// backdate entries instead of sleeping.
///
/// Scope is strict: only `<hash>.<ext>` (and a crashed write's
/// `<hash>.tmp-<token>.<ext>`) are candidates, for the extensions the
/// per-project caches use — `.mp4` proxies, `.mkv` export chunks, `.m4a`
/// audio masters, `.wave` waveforms, `.wav` transcribe proxies, `.json`
/// keyframe lists, sampler metadata and transcribe turns markers, `.jsonl`
/// transcribe sidecar output, `.rgb` thumbnails, `.raw` sampled buffers,
/// `.png` stills and `.ppm` perception contact sheets.
/// The black filler
/// files live in a sibling directory (`nle/black/`) and are never touched;
/// neither is any other file that happens to share the directory.
pub fn prune_at(
    dir: &Path,
    max_age: Duration,
    now: SystemTime,
    dry_run: bool,
) -> Result<PruneReport, ProxyError> {
    let mut report = PruneReport::default();
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        // No cache yet is not an error: there is nothing to prune.
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(report),
        Err(e) => return Err(e.into()),
    };
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if !is_entry_name(name) {
            continue;
        }
        // `symlink_metadata`: never follow a link out of the cache.
        let Ok(meta) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if !meta.file_type().is_file() {
            continue;
        }
        // A future mtime (clock skew) counts as new, so it is kept.
        let age = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .unwrap_or_default();
        if age <= max_age {
            report.kept += 1;
            report.kept_bytes += meta.len();
            continue;
        }
        if !dry_run && std::fs::remove_file(entry.path()).is_err() {
            report.failed += 1;
            continue;
        }
        report.removed += 1;
        report.bytes += meta.len();
    }
    Ok(report)
}

/// A cache entry's name: `<hash>.<ext>`, or a crashed write's
/// `<hash>.tmp-<token>.<ext>`. The hash is written as `{hash:x}`, so it is
/// 1–16 hex digits; anything else is not ours to delete.
pub(super) fn is_entry_name(name: &str) -> bool {
    let Some((stem, ext)) = name.rsplit_once('.') else {
        return false;
    };
    if !matches!(
        ext,
        "mp4" | "mkv" | "m4a" | "wave" | "wav" | "json" | "jsonl" | "rgb" | "raw" | "png" | "ppm"
    ) {
        return false;
    }
    let (hash, pid) = match stem.split_once(".tmp-") {
        Some((hash, pid)) => (hash, Some(pid)),
        None => (stem, None),
    };
    !hash.is_empty()
        && hash.len() <= 16
        && hash.bytes().all(|b| b.is_ascii_hexdigit())
        && pid.is_none_or(|p| {
            !p.is_empty() && p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        })
}

/// A render-local uniquifier for the tmp names below. The pid guards against
/// *other* processes, but this process renders from several threads (the
/// preview worker and the key handler both can), and two renders landing on
/// one tmp name drove two ffmpegs into one file and renamed a corrupt
/// result into the cache.
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// The tmp name a render writes into: `<base>.tmp-<pid>-<seq>.mp4` (still
/// ending in `.mp4` so ffmpeg infers the muxer, and still a prune candidate
/// if the process crashes mid-render).
pub fn tmp_file(base: &str) -> String {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{base}.tmp-{}-{seq}.mp4", std::process::id())
}

/// A cached entry is a hit only when it is a *complete* file: a zero-length
/// one (a disk that filled, an interrupted copy) would otherwise be served
/// forever — the hash never changes, so nothing would ever re-render it.
pub(super) fn complete(path: &std::path::Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.len() > 0)
}
