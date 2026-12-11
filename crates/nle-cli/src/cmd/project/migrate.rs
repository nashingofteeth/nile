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
    // Resolve/validate before walking anchors: `annotation_span` and the
    // clamp use the clip source boundary, which divides by `speed`.
    project.validate().context("v25 project body is invalid")?;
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

    // Write through the one safe path: validate, clamp every sequence, resolve
    // a symlink to the real file, carry the existing mode, and rename a temp
    // into place. A structurally invalid body is refused before the write, not
    // left as a v26 file the loader will reject.
    let mut migrated: Project =
        serde_json::from_value(value).context("migrated project body does not match the model")?;
    // This body came from a file that was never through `load`, so validate
    // before `clamp_project_all` selects its sequences: a bad `active` (or an
    // empty list) must refuse, not panic inside the clamp.
    migrated
        .validate()
        .context("migrated project body is invalid")?;
    let notes = nle_core::edit::clamp_project_all(&mut migrated);
    let backup = backup(project_path, "v25")?;
    migrated
        .save(project_path)
        .with_context(|| format!("write migrated project {}", project_path.display()))?;
    say!("converted {converted_count} point marker(s) to sequence anchors");
    for note in notes {
        say!("{note}");
    }
    say!("backup: {}", backup.display());
    reset_history(project_path)?;
    Ok(())
}

/// Back up and remove a pre-v29 history sidecar, in the current keyed
/// directory and in the old `.nile/<stem>/` layout. A current sidecar is left
/// alone; a missing one is not an error.
fn reset_history(project_path: &Path) -> Result<()> {
    reset_history_at(&Histories::sidecar_path(project_path), false)?;
    // The old layout is refused by the loader, so back it up and remove it
    // even when its version looks current.
    reset_history_at(
        &nle_core::state::legacy_stem_history_path(project_path),
        true,
    )?;
    reset_history_at(&nle_core::state::legacy_history_path(project_path), false)?;
    Ok(())
}

fn reset_history_at(path: &Path, force: bool) -> Result<()> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Ok(());
    };
    let version = serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.get("version").and_then(Value::as_u64))
        .unwrap_or(0);
    if !force && version >= u64::from(HISTORY_VERSION) {
        return Ok(());
    }
    let backup = backup(path, &format!("v{version}"))?;
    std::fs::remove_file(path)
        .with_context(|| format!("remove incompatible history {}", path.display()))?;
    if force {
        say!(
            "old-layout history at {}; backed up to {} and reset",
            path.display(),
            backup.display()
        );
    } else {
        say!(
            "history v{version} is incompatible with v{HISTORY_VERSION}; backed up to {} and reset",
            backup.display()
        );
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::annotation::{Anchor, ClipPoint};
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{Actor, AnnotationKind, Provenance, Seconds};
    use serde_json::json;

    fn v25_fixture(dir: &Path) -> (PathBuf, u32) {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::media::RawProbe {
            streams: vec![nle_core::media::RawStream {
                index: 0,
                codec_type: Some("video".into()),
                codec_name: Some("h264".into()),
                width: Some(320),
                height: Some(240),
                r_frame_rate: Some("30/1".into()),
                ..Default::default()
            }],
            format: nle_core::media::RawFormat {
                format_name: "mp4".into(),
                duration: Some("10".into()),
                ..Default::default()
            },
        };
        let (asset, _) = p.add_asset("/media/a.mp4".into(), probe).unwrap();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
            1,
            asset,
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
    fn rewrite(path: &Path, value: &Value) {
        std::fs::write(path, serde_json::to_string_pretty(value).unwrap()).unwrap();
    }

    fn version(path: &Path) -> u64 {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        value["version"].as_u64().unwrap()
    }

    #[test]
    fn migrate_refuses_a_body_that_would_not_load() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let mut value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["asset"] = json!(99);
        rewrite(&path, &value);

        let err = cmd_project(&path, &ProjectCmd::Migrate).unwrap_err();
        assert!(format!("{err:#}").contains("asset #99"), "{err:#}");
        assert_eq!(
            version(&path),
            25,
            "a refused migration leaves v25 in place"
        );
    }

    #[test]
    fn migrate_refuses_a_zero_speed_body() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let mut value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["speed"] =
            json!("0/1");
        rewrite(&path, &value);

        let err = cmd_project(&path, &ProjectCmd::Migrate).unwrap_err();
        assert!(format!("{err:#}").contains("non-positive speed"), "{err:#}");
        assert_eq!(
            version(&path),
            25,
            "a refused migration leaves v25 in place"
        );
    }

    #[test]
    fn a_damaged_v25_is_refused_before_the_write() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let mut value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let sequences = value["sequences"].as_array_mut().expect("sequences");
        let first = sequences[0].clone();
        sequences.push(first);
        rewrite(&path, &value);

        let err = cmd_project(&path, &ProjectCmd::Migrate).unwrap_err();
        assert!(format!("{err:#}").contains("duplicated"), "{err:#}");
        assert_eq!(version(&path), 25, "the damaged v25 is not rewritten");
    }

    #[cfg(unix)]
    #[test]
    fn migrating_through_a_symlink_updates_the_real_file() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let real_dir = dir.path().join("real");
        std::fs::create_dir_all(&real_dir).unwrap();
        let (real, _) = v25_fixture(&real_dir);
        let alias = dir.path().join("alias.json");
        symlink(&real, &alias).unwrap();

        cmd_project(&alias, &ProjectCmd::Migrate).unwrap();
        assert!(
            std::fs::symlink_metadata(&alias)
                .unwrap()
                .file_type()
                .is_symlink(),
            "the alias stays a symlink"
        );
        assert_eq!(version(&real), 26, "the real file is migrated");
    }

    #[cfg(unix)]
    #[test]
    fn migrating_preserves_an_existing_projects_mode() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o644, "the atomic replace carries the old mode");
    }
}
