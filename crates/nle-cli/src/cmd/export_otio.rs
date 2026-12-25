//! `nile export-otio`: write a DaVinci Resolve-compatible OpenTimelineIO
//! document from a nile sequence. Pure serialization in `nle-core`; this
//! module only chooses the sequence, prints warnings and writes the file.

use nle_store::prelude::*;
use std::collections::BTreeSet;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use nle_core::{
    MediaOrigins, OtioExportError, OtioExportOptions, Project, export_otio_with_origins,
};

use crate::{say, say_err};

mod bake;

pub(crate) fn cmd_export_otio(
    project_path: &Path,
    output: &Path,
    sequence: Option<u32>,
    strict: bool,
    bake_effects: bool,
) -> Result<()> {
    let project = Project::load(project_path)?;
    let sequence = sequence.unwrap_or_else(|| project.active_id());
    // Resolve symlinks and `..` exactly as Project::save does: a relative
    // asset path belongs beside the real project file, not the link spelling.
    let real = std::fs::canonicalize(project_path)
        .or_else(|_| std::path::absolute(project_path))
        .unwrap_or_else(|_| project_path.to_path_buf());
    let base = real.parent().unwrap_or_else(|| Path::new("."));
    let mut baked = if bake_effects {
        Some(bake::bake_effect_spans(
            &project, sequence, output, base, strict,
        )?)
    } else {
        None
    };
    let export_project = baked.as_ref().map_or(&project, |b| &b.project);
    let empty = BTreeSet::new();
    let skip = baked.as_ref().map_or(&empty, |b| &b.baked_assets);
    let origins = media_origins(export_project, sequence, base, skip);
    let export = export_otio_with_origins(
        export_project,
        sequence,
        base,
        &OtioExportOptions { strict },
        &origins,
    )
    .map_err(|error| match error {
        OtioExportError::Lossy(features) => {
            for feature in &features {
                say_err!("lossy: {feature}");
            }
            anyhow::anyhow!(
                "OTIO export refused: {} lossy feature(s) — rerun without --strict to write them with warnings",
                features.len()
            )
        }
        other => anyhow::Error::new(other),
    })?;
    for feature in &export.lossy {
        say_err!("warning: {feature}");
    }
    if output == Path::new("-") {
        say!("{}", export.json.trim_end_matches('\n'));
    } else {
        if let Some(baked) = baked.as_mut() {
            baked.publish()?;
        }
        if let Err(error) = write_atomic(output, export.json.as_bytes()) {
            if let Some(baked) = baked.as_mut() {
                baked.cleanup_published();
            }
            return Err(error);
        }
        say!(
            "✓ exported {} — {} track(s), {} clip(s), {} warning(s)",
            output.display(),
            export.track_count,
            export.clip_count,
            export.lossy.len()
        );
    }
    Ok(())
}

/// Read each referenced asset's embedded start timecode so Resolve's
/// timecode-absolute OTIO ranges overlap the file's timecode. Missing or
/// unreadable media (or media with no timecode) keeps the zero origin.
fn media_origins(
    project: &Project,
    sequence: u32,
    base: &Path,
    skip: &BTreeSet<u32>,
) -> MediaOrigins {
    let Some(seq) = project.sequence(sequence) else {
        return MediaOrigins::new();
    };
    let mut origins = MediaOrigins::new();
    for asset in &project.media {
        if skip.contains(&asset.id)
            || !project
                .asset_usage_scoped(asset.id)
                .iter()
                .any(|(seq_id, _)| *seq_id == seq.id)
        {
            continue;
        }
        let path = if asset.path.is_absolute() {
            asset.path.clone()
        } else {
            base.join(&asset.path)
        };
        match nle_ffmpeg::start_timecode(&path) {
            Ok(Some(origin)) => {
                origins.insert(asset.id, origin);
            }
            Ok(None) => {}
            Err(error) => say_err!(
                "warning: media #{} {}: start timecode unavailable ({error}); exported with zero origin",
                asset.id,
                path.display()
            ),
        }
    }
    origins
}

/// Resolve a symlink chain (including a dangling final target) to the path
/// the rename should replace, so the user's link always survives.
fn follow_symlinks(path: &Path) -> PathBuf {
    let mut current = path.to_path_buf();
    for _ in 0..16 {
        match std::fs::symlink_metadata(&current) {
            Ok(meta) if meta.file_type().is_symlink() => {
                let Ok(link) = std::fs::read_link(&current) else {
                    break;
                };
                current = if link.is_absolute() {
                    link
                } else {
                    current
                        .parent()
                        .filter(|p| !p.as_os_str().is_empty())
                        .unwrap_or_else(|| Path::new("."))
                        .join(link)
                };
            }
            Ok(_) => {
                return std::fs::canonicalize(&current).unwrap_or(current);
            }
            Err(_) => return current,
        }
    }
    current
}

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    // Follow an existing symlink so the link survives, like Project::save.
    let target = follow_symlinks(path);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let name = target
        .file_name()
        .ok_or_else(|| anyhow::anyhow!("{} is not a file path", path.display()))?;
    let existing_perms = std::fs::metadata(&target).ok().map(|m| m.permissions());
    let mut attempt = 0u32;
    let (tmp_path, mut file) = loop {
        let tmp_name = format!(
            ".{}.tmp-{}-{attempt}",
            name.to_string_lossy(),
            std::process::id()
        );
        let candidate = parent.join(tmp_name);
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => break (candidate, file),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempt < 100 => {
                attempt += 1;
            }
            Err(e) => {
                return Err(e)
                    .with_context(|| format!("creating a temp file beside {}", path.display()));
            }
        }
    };
    let result = (|| -> std::io::Result<()> {
        file.write_all(bytes)?;
        file.sync_all()?;
        if let Some(perms) = existing_perms {
            std::fs::set_permissions(&tmp_path, perms)?;
        }
        drop(file);
        std::fs::rename(&tmp_path, &target)
    })();
    if let Err(error) = result {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(error).with_context(|| format!("writing {}", path.display()));
    }
    Ok(())
}
