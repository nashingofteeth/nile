//! `nile export-otio`: write a DaVinci Resolve-compatible OpenTimelineIO
//! document from a nile sequence. Pure serialization in `nle-core`; this
//! module only chooses the sequence, prints warnings and writes the file.

use std::io::Write as _;
use std::path::Path;

use anyhow::{Context, Result};
use nle_core::Project;
use nle_core::{OtioExportError, OtioExportOptions, export_otio};

use crate::{say, say_err};

pub(crate) fn cmd_export_otio(
    project_path: &Path,
    output: &Path,
    sequence: Option<u32>,
    strict: bool,
) -> Result<()> {
    let project = Project::load(project_path)?;
    let sequence = sequence.unwrap_or_else(|| project.active_id());
    let abs = std::path::absolute(project_path).unwrap_or_else(|_| project_path.to_path_buf());
    let base = abs.parent().unwrap_or_else(|| Path::new("."));
    let export = export_otio(
        &project,
        sequence,
        base,
        &OtioExportOptions { strict },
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
        write_atomic(output, export.json.as_bytes())?;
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

fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating a temp file beside {}", path.display()))?;
    tmp.as_file()
        .write_all(bytes)
        .with_context(|| format!("writing {}", path.display()))?;
    if let Ok(metadata) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(tmp.path(), metadata.permissions());
    }
    tmp.persist(path)
        .map_err(|e| anyhow::anyhow!("writing {}: {}", path.display(), e.error))?;
    Ok(())
}
