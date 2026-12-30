//! Media probing and pool helpers shared by the import commands.

use super::*;

/// Media extensions probed when importing a `--media` directory.
pub(crate) const MEDIA_EXTS: &[&str] = &[
    "mp4", "mov", "mkv", "m4v", "avi", "webm", "wav", "mp3", "m4a", "aac", "flac", "ogg",
];

/// Expand `~`/`~/…` without a shell. `~user` is left alone: resolving
/// another account's home is not needed here.
pub(crate) fn expand_tilde(path: &Path) -> PathBuf {
    let Some(text) = path.to_str() else {
        return path.to_path_buf();
    };
    let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
        return path.to_path_buf();
    };
    if text == "~" {
        return home;
    }
    if let Some(rest) = text.strip_prefix("~/") {
        return home.join(rest);
    }
    path.to_path_buf()
}

/// Reject a path the project could never store. `Path` is an `OsStr`
/// (arbitrary bytes on Unix); the model serializes an asset path as a UTF-8
/// `String`, so a non-UTF-8 path only fails at save — after probing, adding
/// and printing the asset. Validate first instead: the error names the lossy
/// display (`Path::display`) so the user can find the file.
pub(crate) fn validate_import_path(path: &Path) -> Result<()> {
    if path.to_str().is_some() {
        return Ok(());
    }
    bail!(
        "{}: path is not valid UTF-8 — nile.json stores paths as UTF-8, so rename it and import again",
        path.display()
    )
}

/// The batch form of [`validate_import_path`]: refuse every non-UTF-8 member
/// before probing, adding or printing anything, so a valid sibling is not
/// half-imported.
pub(crate) fn validate_import_paths(paths: &[PathBuf]) -> Result<()> {
    let bad: Vec<String> = paths
        .iter()
        .filter_map(|path| validate_import_path(path).err().map(|e| e.to_string()))
        .collect();
    if bad.is_empty() {
        Ok(())
    } else {
        bail!("{}", bad.join("; "))
    }
}

/// Expand import arguments into canonical files. A directory contributes its
/// immediate media files, matching the EDL `--media` scan; nested directories
/// are left to the picker. Missing paths and empty directories are returned as
/// warnings instead of aborting the batch.
pub(crate) fn expand_import_paths(paths: &[PathBuf]) -> (Vec<PathBuf>, Vec<String>) {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut seen = HashSet::new();
    for raw in paths {
        let raw = expand_tilde(raw);
        let canonical = match raw.canonicalize() {
            Ok(p) => p,
            Err(_) => {
                errors.push(format!("{}: not found", raw.display()));
                continue;
            }
        };
        if canonical.is_dir() {
            let mut found: Vec<PathBuf> = Vec::new();
            match std::fs::read_dir(&canonical) {
                Ok(entries) => {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let is_media = path
                            .extension()
                            .and_then(|e| e.to_str())
                            .is_some_and(|e| MEDIA_EXTS.iter().any(|m| e.eq_ignore_ascii_case(m)));
                        if path.is_file() && is_media {
                            found.push(path);
                        }
                    }
                }
                Err(e) => {
                    errors.push(format!("{}: {e}", raw.display()));
                    continue;
                }
            }
            found.sort();
            if found.is_empty() {
                errors.push(format!("no media files in {}", raw.display()));
                continue;
            }
            for path in found {
                if let Ok(path) = path.canonicalize()
                    && seen.insert(path.clone())
                {
                    files.push(path);
                }
            }
        } else if canonical.is_file() {
            if seen.insert(canonical.clone()) {
                files.push(canonical);
            }
        } else {
            errors.push(format!("{}: not a file or directory", raw.display()));
        }
    }
    (files, errors)
}

/// Match a reel/clip name to a pooled asset in three tiers — exact
/// filename, exact stem, then a case-insensitive substring at a stem
/// **edge** — and only when a tier binds **exactly one** asset. Two
/// constraints keep generic reels from silently binding an unrelated
/// file: `AX` (the placeholder for unnamed aux media) is a substring of
/// stems like `taxi` but aligns with none of their edges, and a tie (e.g.
/// `red_a` + `red_b` for needle `red`) stays unresolved so the caller can
/// report the real problem. The uniqueness rule applies to the exact
/// tiers too: with `/a/red.mp4` and `/b/red.mp4` pooled, a bare
/// `red.mp4` is ambiguous — first-match-in-pool-order is a decision, not
/// evidence.
pub(crate) fn match_asset(project: &Project, needle: &str) -> Option<u32> {
    let needle = needle.to_lowercase();
    let needle_stem = Path::new(&needle)
        .file_stem()
        .map(|s| s.to_string_lossy().to_lowercase())
        .unwrap_or_else(|| needle.clone());
    let mut by_file: Vec<u32> = Vec::new();
    let mut by_stem: Vec<u32> = Vec::new();
    let mut fuzzy: Vec<u32> = Vec::new();
    for a in &project.media {
        let file = a
            .path
            .file_name()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let stem = a
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        // Filename is stronger evidence than stem: `red.mp4` must prefer
        // the `.mp4` even when a `red.mkv` is pooled alongside.
        if file == needle {
            by_file.push(a.id);
            continue;
        }
        if stem == needle || file == needle_stem || stem == needle_stem {
            by_stem.push(a.id);
            continue;
        }
        // An empty stem (or needle stem) matches everything — that is not
        // information, don't match on it.
        if !stem.is_empty() && !needle_stem.is_empty() && (fuzzy_edge(&stem, &needle_stem)) {
            fuzzy.push(a.id);
        }
    }
    if !by_file.is_empty() {
        return unique(by_file);
    }
    if !by_stem.is_empty() {
        return unique(by_stem);
    }
    unique(fuzzy)
}

/// The one id in `ids`, or `None` when zero or several — an ambiguous
/// match is not a match.
pub(crate) fn unique(mut ids: Vec<u32>) -> Option<u32> {
    if ids.len() == 1 { ids.pop() } else { None }
}

/// Substring match at an edge: `red` matches `red_start` (as a prefix) and
/// `out_red` (as a suffix), but not inside `taxi` for needle `ax`.
pub(crate) fn fuzzy_edge(needle: &str, hay: &str) -> bool {
    hay.starts_with(needle)
        || hay.ends_with(needle)
        || needle.starts_with(hay)
        || needle.ends_with(hay)
}

/// Order `(directory entry, canonical target)` candidates by the media
/// entry's own path so pooling matches `expand_import_paths` regardless of
/// filesystem readdir order or symlink target names.
pub(super) fn sort_pool_candidates(candidates: &mut [(PathBuf, PathBuf)]) {
    candidates.sort_by(|a, b| a.0.cmp(&b.0));
}

/// Probe every media file in `dir` into the pool; returns how many files were
/// seen (whether or not they were already pooled).
pub(crate) fn pool_media_dir(project: &mut Project, dir: &Path) -> Result<(usize, Vec<String>)> {
    let mut notes = Vec::new();
    let mut candidates: Vec<(PathBuf, PathBuf)> = Vec::new();
    for entry in
        std::fs::read_dir(dir).with_context(|| format!("reading media dir {}", dir.display()))?
    {
        let path = entry?.path();
        let is_media = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| MEDIA_EXTS.contains(&e.to_lowercase().as_str()))
            .unwrap_or(false);
        if !path.is_file() || !is_media {
            continue;
        }
        // A candidate list, not a promise: skip what can't be read.
        match path.canonicalize() {
            Ok(canonical) => candidates.push((path, canonical)),
            Err(_) => notes.push(format!("warning: skipping {} — not found", path.display())),
        }
    }
    // Deterministic pool order: asset ids must not depend on filesystem
    // readdir order across EDL/OTIO imports. Sort by the directory-entry path
    // (not the canonical target), matching `expand_import_paths`.
    sort_pool_candidates(&mut candidates);
    // The pool is serialized into `nile.json` as UTF-8 paths: refuse the whole
    // scan before probing, so a valid neighbour is not half-pooled and the
    // eventual save cannot fail after the assets were already added. The
    // canonical spelling is what the project stores; the original spelling is
    // what the user sees in a skip note.
    let canonical_paths: Vec<PathBuf> = candidates.iter().map(|(_, p)| p.clone()).collect();
    validate_import_paths(&canonical_paths)?;
    let mut seen = 0usize;
    for (path, canonical) in candidates {
        if project.asset_by_path(&canonical).is_none() {
            match probe(&canonical) {
                Ok(report) => {
                    project.add_asset(canonical, report)?;
                }
                Err(e) => {
                    notes.push(format!("warning: skipping {} — {e}", path.display()));
                    continue;
                }
            }
        }
        seen += 1;
    }
    Ok((seen, notes))
}
