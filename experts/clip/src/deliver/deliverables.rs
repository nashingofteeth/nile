//! Inspect delivered renders and collect them into a clean delivery folder.
//!
//! The reports directory is nile-owned expert state (`reports/intent-N.json`);
//! this command only reads it and the workspace outputs. A report naming a
//! file outside the workspace is refused, and `--prune` removes only `.mp4`
//! files this command owns.

use std::path::{Path, PathBuf};

use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// The fields of a delivery report this command needs.
#[derive(Debug, Deserialize)]
struct ReportRef {
    intent: u64,
    output: String,
    #[serde(default)]
    sequence: u32,
    #[serde(default)]
    aspect: Option<String>,
}

/// One delivered clip.
#[derive(Debug, Clone, Serialize)]
pub struct Delivered {
    /// Intent id.
    pub intent: u64,
    /// Rendered sequence.
    pub sequence: u32,
    /// Deliverable aspect (`9x16`/`16x9`), when the report names one.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aspect: Option<String>,
    /// Absolute output path recorded by the report.
    pub output: String,
    /// Whether the file still exists.
    pub exists: bool,
    /// File size, when it exists.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
}

/// The deliverables summary.
#[derive(Debug, Clone, Serialize)]
pub struct DeliverablesReport {
    /// Workspace-relative collection directory, when `--out` was given.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dir: Option<String>,
    /// Every reported delivery, ordered by intent.
    pub clips: Vec<Delivered>,
    /// Files linked/copied into `dir`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub copied: Vec<String>,
    /// Stale `.mp4` files removed from `dir`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pruned: Vec<String>,
}

fn relative(workspace: &Path, path: &Path) -> String {
    path.strip_prefix(workspace)
        .unwrap_or(path)
        .display()
        .to_string()
}

/// Collect delivered renders, optionally into `out` (workspace-relative).
pub fn deliverables(
    context: &mut ExpertContext,
    out: Option<&Path>,
    prune: bool,
) -> Result<DeliverablesReport, Error> {
    let workspace = context.workspace().to_path_buf();
    let reports = workspace.join("reports");
    let mut clips = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&reports) {
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !name.starts_with("intent-")
                || path.extension().and_then(|value| value.to_str()) != Some("json")
            {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|error| Error::Io {
                path: path.clone(),
                detail: error.to_string(),
            })?;
            let report: ReportRef =
                serde_json::from_slice(&bytes).map_err(|error| Error::Json {
                    path: path.clone(),
                    detail: error.to_string(),
                })?;
            let output = PathBuf::from(&report.output);
            let metadata = std::fs::metadata(&output).ok();
            clips.push(Delivered {
                intent: report.intent,
                sequence: report.sequence,
                aspect: report.aspect.clone(),
                output: report.output,
                exists: metadata.is_some(),
                bytes: metadata.map(|meta| meta.len()),
            });
        }
    }
    clips.sort_by(|left, right| (left.intent, &left.aspect).cmp(&(right.intent, &right.aspect)));

    let mut copied = Vec::new();
    let mut pruned = Vec::new();
    let dir = match out {
        Some(out) => {
            let target = if out.is_absolute() {
                out.to_path_buf()
            } else {
                workspace.join(out)
            };
            let dir = nle_expert_kit::ensure_dir_inside(&workspace, &target)
                .map_err(|error| Error::Invalid(format!("--out {}: {error}", target.display())))?;
            for clip in &clips {
                if !clip.exists {
                    continue;
                }
                let source = std::fs::canonicalize(&clip.output).map_err(|error| Error::Io {
                    path: PathBuf::from(&clip.output),
                    detail: error.to_string(),
                })?;
                let root = std::fs::canonicalize(&workspace).map_err(|error| Error::Io {
                    path: workspace.clone(),
                    detail: error.to_string(),
                })?;
                if !source.starts_with(&root) {
                    return Err(Error::OutsideWorkspace(source));
                }
                let name = match &clip.aspect {
                    Some(aspect) => format!("intent-{}-{aspect}.mp4", clip.intent),
                    None => format!("intent-{}.mp4", clip.intent),
                };
                let destination = dir.join(&name);
                if std::fs::symlink_metadata(&destination).is_ok() {
                    std::fs::remove_file(&destination).map_err(|error| Error::Io {
                        path: destination.clone(),
                        detail: error.to_string(),
                    })?;
                }
                if std::fs::hard_link(&source, &destination).is_err() {
                    std::fs::copy(&source, &destination).map_err(|error| Error::Io {
                        path: destination.clone(),
                        detail: error.to_string(),
                    })?;
                }
                copied.push(name);
            }
            copied.sort();
            if prune {
                let expected: std::collections::BTreeSet<&str> =
                    copied.iter().map(String::as_str).collect();
                if let Ok(entries) = std::fs::read_dir(&dir) {
                    for entry in entries.flatten() {
                        let path = entry.path();
                        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
                            continue;
                        };
                        if path.is_file()
                            && name.starts_with("intent-")
                            && name.to_ascii_lowercase().ends_with(".mp4")
                            && !expected.contains(name)
                            && std::fs::remove_file(&path).is_ok()
                        {
                            pruned.push(name.to_string());
                        }
                    }
                }
                pruned.sort();
            }
            Some(relative(&workspace, &dir))
        }
        None => None,
    };

    Ok(DeliverablesReport {
        dir,
        clips,
        copied,
        pruned,
    })
}
