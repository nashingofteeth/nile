//! `nile project migrate`: the explicit v25→v26 anchor conversion.
//!
//! There is no silent compatibility: a v25 project is read as raw JSON, point
//! markers are resolved through its tracks and rewritten as `Anchor::Sequence`
//! (`{on:"sequence", time}`), and the file is written as v26 after a backup.
//! The v28 undo sidecar cannot be replayed by v29; it is backed up and reset,
//! which is the same manual recovery the version error used to require.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use nle_core::Project;
use nle_core::annotation::{Anchor, AnnotationKind};
use nle_core::edit::{HISTORY_VERSION, Histories};
use nle_core::project::PROJECT_VERSION;
use serde_json::{Value, json};

use crate::cli::ProjectCmd;
use crate::say;

pub(crate) fn cmd_project(project_path: &Path, action: &ProjectCmd) -> Result<()> {
    match action {
        ProjectCmd::Migrate => migrate(project_path),
    }
}

fn migrate(project_path: &Path) -> Result<()> {
    let text = std::fs::read_to_string(project_path)
        .with_context(|| format!("read {}", project_path.display()))?;
    let mut value: Value = serde_json::from_str(&text).context("project is not valid JSON")?;
    let version = value
        .get("version")
        .and_then(Value::as_u64)
        .ok_or_else(|| anyhow::anyhow!("project has no version field"))?;
    if version > u64::from(PROJECT_VERSION) {
        bail!(
            "project v{version} is newer than this build (v{PROJECT_VERSION}); \
             upgrade nile instead of migrating"
        );
    }
    if version == u64::from(PROJECT_VERSION) {
        // Still repair an old undo sidecar from a hand-converted file.
        reset_history(project_path)?;
        say!("project is already v{PROJECT_VERSION}; nothing to convert");
        return Ok(());
    }
    if version != 25 {
        bail!("only v25→v{PROJECT_VERSION} migration is supported; this file is v{version}");
    }

    // Load the old body without the version gate, then resolve each point
    // marker through the same track maths the model uses.
    value["version"] = json!(PROJECT_VERSION);
    let project: Project = serde_json::from_value(value.clone())
        .context("v25 project body does not match the model")?;
    let mut converted = Vec::new();
    for annotation in &project.annotations {
        if matches!(annotation.kind, AnnotationKind::Marker { .. })
            && let Anchor::Timeline { start, end } = &annotation.anchor
            && start == end
            && let Some((at, _)) = project.annotation_span(annotation)
        {
            converted.push((annotation.id, at));
        }
    }
    let converted_count = converted.len();
    if let Some(annotations) = value.get_mut("annotations").and_then(Value::as_array_mut) {
        for annotation in annotations {
            let Some(id) = annotation.get("id").and_then(Value::as_u64) else {
                continue;
            };
            if let Some((_, at)) = converted
                .iter()
                .find(|(marker, _)| u64::from(*marker) == id)
            {
                annotation["anchor"] = serde_json::to_value(Anchor::Sequence { time: *at })?;
            }
        }
    }

    let backup = backup(project_path, "v25")?;
    write_atomic(project_path, &value)?;
    say!("converted {converted_count} point marker(s) to sequence anchors");
    say!("backup: {}", backup.display());
    reset_history(project_path)?;
    Ok(())
}

/// Back up and remove a pre-v29 history sidecar. A current sidecar is left
/// alone; a missing one is not an error.
fn reset_history(project_path: &Path) -> Result<()> {
    let path = Histories::sidecar_path(project_path);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Ok(());
    };
    let version = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.get("version").and_then(Value::as_u64))
        .unwrap_or(0);
    if version >= u64::from(HISTORY_VERSION) {
        return Ok(());
    }
    let backup = backup(&path, &format!("v{version}"))?;
    std::fs::remove_file(&path)
        .with_context(|| format!("remove incompatible history {}", path.display()))?;
    say!(
        "history v{version} is incompatible with v{HISTORY_VERSION}; backed up to {} and reset",
        backup.display()
    );
    Ok(())
}

fn backup(path: &Path, tag: &str) -> Result<PathBuf> {
    let mut candidate = path.as_os_str().to_os_string();
    candidate.push(format!(".{tag}.bak"));
    let mut candidate = PathBuf::from(candidate);
    let mut n = 1;
    while candidate.exists() {
        let mut next = path.as_os_str().to_os_string();
        next.push(format!(".{tag}.bak.{n}"));
        candidate = PathBuf::from(next);
        n += 1;
    }
    std::fs::copy(path, &candidate)
        .with_context(|| format!("back up {} to {}", path.display(), candidate.display()))?;
    Ok(candidate)
}

fn write_atomic(path: &Path, value: &Value) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let temp = tempfile::NamedTempFile::new_in(dir)?;
    std::fs::write(temp.path(), bytes)?;
    temp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::annotation::{Anchor, ClipPoint};
    use nle_core::edit::History;
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{Actor, AnnotationKind, Provenance, Seconds};
    use serde_json::json;

    fn v25_fixture(dir: &Path) -> (PathBuf, u32) {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(10),
        ))];
        let id = p
            .add_annotation(
                1,
                AnnotationKind::Marker {
                    text: Some("point".into()),
                },
                Anchor::Timeline {
                    start: ClipPoint {
                        clip: 1,
                        source: Seconds::from_integer(2),
                    },
                    end: ClipPoint {
                        clip: 1,
                        source: Seconds::from_integer(2),
                    },
                },
                Provenance {
                    actor: Actor::Human,
                    at: 0,
                },
            )
            .unwrap();
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(25);
        let path = dir.join("nile.json");
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        (path, id)
    }

    #[test]
    fn a_v25_point_marker_becomes_a_sequence_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let (path, id) = v25_fixture(dir.path());
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let anchor = value["annotations"]
            .as_array()
            .unwrap()
            .iter()
            .find(|annotation| annotation["id"] == json!(id))
            .unwrap()["anchor"]
            .clone();
        assert_eq!(
            anchor,
            serde_json::to_value(Anchor::Sequence {
                time: Seconds::from_integer(2)
            })
            .unwrap()
        );
        assert!(path.with_extension("json.v25.bak").exists());
    }

    #[test]
    fn an_incompatible_history_is_backed_up_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":28,"stacks":{}}"#).unwrap();
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        assert!(!sidecar.exists());
        assert!(sidecar.with_extension("json.v28.bak").exists());
    }
}
