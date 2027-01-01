//! `nile project migrate`: the explicit v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37→v38
//! conversion.
//!
//! There is no silent compatibility: a v25 project is read as raw JSON, point
//! markers are resolved through its tracks and rewritten as `Anchor::Sequence`
//! (`{on:"sequence", time}`), and the file is written as v38 after a backup.
//! A v26 project gains the defaulted track `sync` flag; a v28 project's
//! flat `Crop.keys` already are the generic flat keyframe shape, so its effect
//! keys carry over and static effects gain no keys; a v29 project gains only
//! the version because its transition kinds are unchanged; a v30 project
//! gains the neutral `eq` colour controls (temperature 6500, tint/highlights/
//! shadows 0) on base effects and keys; a v31 project gains fresh owners for
//! old full-fade transition-only spans (the consumed id was not stored); a
//! v32 project only gains the version because adjustment layers are new; a v33
//! project gains the optional clip link default; a v34 project gains only the
//! version because matte effects are new; a v35 project gains only the version
//! because image mattes are new; a v36 project gains the defaulted luma /
//! non-inverted image-matte options; a v37 project gains only the version
//! because nested-sequence segments are new. A pre-v41 undo sidecar cannot be
//! replayed by v41; it is backed up and reset, which is the same manual
//! recovery the version error used to require.

use nle_store::prelude::*;
use std::path::Path;

use anyhow::{Context, Result, bail};
use nle_core::Project;
use nle_core::annotation::{Anchor, AnnotationKind};
use nle_core::project::PROJECT_VERSION;
use nle_core::timeline::{Segment, TransitionSource};
use serde_json::{Value, json};

use super::migrate_tx::{HistoryReset, backup_file, rollback_project_and_history};
use crate::cli::ProjectCmd;
use crate::say;

pub(crate) fn cmd_project(project_path: &Path, action: &ProjectCmd) -> Result<()> {
    match action {
        ProjectCmd::Migrate => migrate(project_path),
    }
}

/// Pre-v32 files have no owner on a full-fade transition side; give each
/// existing transition-only span a fresh sequence-local id so the strict
/// project invariant holds after the explicit rewrite. The original consumed
/// id was not stored in v31, so it cannot be recovered here.
fn assign_missing_fade_owners(project: &mut Project) -> Result<()> {
    for sequence in &mut project.sequences {
        let mut max = 0u32;
        for track in &sequence.timeline.tracks {
            for segment in &track.segments {
                match segment {
                    Segment::Clip(c) => max = max.max(c.id),
                    Segment::Text(t) => max = max.max(t.id),
                    Segment::Adjustment(a) => max = max.max(a.id),
                    Segment::Sequence(n) => max = max.max(n.id),
                    Segment::Transition(t) => {
                        max = max.max(t.id);
                        if let Some(owner) = t.a.owner() {
                            max = max.max(owner);
                        }
                        if let Some(owner) = t.b.owner() {
                            max = max.max(owner);
                        }
                    }
                    Segment::Gap(_) => {}
                }
            }
        }
        let mut next = max.checked_add(1).filter(|id| *id != u32::MAX);
        for track in &mut sequence.timeline.tracks {
            for si in 0..track.segments.len() {
                let transition_only = match &track.segments[si] {
                    Segment::Transition(t) => t.is_transition_only(
                        si.checked_sub(1).and_then(|i| track.segments.get(i)),
                        track.segments.get(si + 1),
                    ),
                    _ => false,
                };
                if !transition_only {
                    continue;
                }
                let Segment::Transition(t) = &mut track.segments[si] else {
                    continue;
                };
                for side in [&mut t.a, &mut t.b] {
                    if let TransitionSource::Clip { owner, .. } = side
                        && owner.is_none()
                    {
                        let id = next.ok_or_else(|| {
                            anyhow::anyhow!(
                                "no clip id left for a full-fade span in sequence #{}",
                                sequence.id
                            )
                        })?;
                        next = id.checked_add(1).filter(|id| *id != u32::MAX);
                        *owner = Some(id);
                    }
                }
            }
        }
    }
    Ok(())
}

/// Back up and reset incompatible histories without touching the project file
/// (the already-current-version path), all or nothing.
fn reset_history_transaction(project_path: &Path) -> Result<()> {
    let mut resets = HistoryReset::plan(project_path)?;
    HistoryReset::backup_all(&mut resets)?;
    if let Err(error) = HistoryReset::remove_all(&mut resets) {
        return match HistoryReset::rollback(&mut resets) {
            Ok(()) => Err(error),
            Err(rollback) => Err(anyhow::anyhow!("{error:#}; {rollback:#}")),
        };
    }
    for notice in HistoryReset::notices(&resets) {
        say!("{notice}");
    }
    Ok(())
}

fn check_migratable_version(version: u64) -> Result<()> {
    if version == 27 {
        bail!(
            "project v27 is not migrated (only v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 are) — \
             rebuild with ./demo.sh or `nile init` (v{PROJECT_VERSION})"
        );
    }
    if !matches!(
        version,
        25 | 26 | 28 | 29 | 30 | 31 | 32 | 33 | 34 | 35 | 36 | 37
    ) {
        bail!(
            "only v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37→v{PROJECT_VERSION} migration is supported; this file is v{version}"
        );
    }
    Ok(())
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
        // Validate the current body before touching its sidecar: an invalid
        // hand-edited current-version file must not have its history backed up and reset.
        Project::load(project_path).context("project body is invalid")?;
        // Still repair an old undo sidecar from a hand-converted file, all or
        // nothing so a failed reset leaves every sidecar in place.
        reset_history_transaction(project_path)?;
        say!("project is already v{PROJECT_VERSION}; nothing to convert");
        return Ok(());
    }
    check_migratable_version(version)?;

    // Load the old body without the version gate. A v25 body converts point
    // markers; v26 only gains the defaulted `Track.sync` flag.
    value["version"] = json!(PROJECT_VERSION);
    let mut project: Project =
        serde_json::from_value(value.clone()).context("project body does not match the model")?;
    assign_missing_fade_owners(&mut project)?;
    value = serde_json::to_value(&project).context("project body does not serialize")?;
    // Resolve/validate before walking anchors: `annotation_span` and the
    // clamp use the clip source boundary, which divides by `speed`.
    project.validate().context("project body is invalid")?;
    let mut converted = Vec::new();
    if version == 25 {
        for annotation in &project.annotations {
            if matches!(annotation.kind, AnnotationKind::Marker { .. })
                && let Anchor::Timeline { start, end } = &annotation.anchor
                && start == end
                && let Some((at, _)) = project.annotation_span(annotation)
            {
                converted.push((annotation.id, at));
            }
        }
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
    }
    let converted_count = converted.len();

    // Write through the one safe path: validate, clamp every sequence, resolve
    // a symlink to the real file, carry the existing mode, and rename a temp
    // into place. A structurally invalid body is refused before the write, not
    // left as a current-version file the loader will reject.
    let mut migrated: Project =
        serde_json::from_value(value).context("migrated project body does not match the model")?;
    // This body came from a file that was never through `load`, so validate
    // before `clamp_project_all` selects its sequences: a bad `active` (or an
    // empty list) must refuse, not panic inside the clamp.
    migrated
        .validate()
        .context("migrated project body is invalid")?;
    let notes = nle_core::edit::clamp_project_all(&mut migrated);
    // A migration rewrites the whole body (and may clamp it); bump once like
    // `Document::rebuild`, so CAS clients never see the new file under the old
    // revision.
    migrated.bump_revision();
    // Validate everything and plan the history reset before touching disk, so
    // a refused body or unreadable sidecar creates no backup and rewrites
    // nothing.
    let original_permissions = std::fs::metadata(project_path)
        .ok()
        .map(|meta| meta.permissions());
    let mut resets = HistoryReset::plan(project_path)?;
    HistoryReset::backup_all(&mut resets)?;
    let backup = match backup_file(project_path, &format!("v{version}")) {
        Ok(path) => path,
        Err(error) => {
            HistoryReset::cleanup_backups(&mut resets);
            return Err(error);
        }
    };
    if let Err(error) = migrated
        .save(project_path)
        .with_context(|| format!("write migrated project {}", project_path.display()))
    {
        let _ = std::fs::remove_file(&backup);
        HistoryReset::cleanup_backups(&mut resets);
        return Err(error);
    }
    // History reset commits with the project write: if removing an old
    // sidecar fails, restore the project and every removed sidecar and remove
    // the backups so the failed migration leaves the old state intact.
    if let Err(error) = HistoryReset::remove_all(&mut resets) {
        return match rollback_project_and_history(
            project_path,
            text.as_bytes(),
            original_permissions,
            &backup,
            &mut resets,
        ) {
            Ok(()) => Err(error),
            Err(rollback) => Err(anyhow::anyhow!("{error:#}; {rollback:#}")),
        };
    }
    if version == 25 {
        say!("converted {converted_count} point marker(s) to sequence anchors");
    } else if version == 28 {
        say!("upgraded the project to v{PROJECT_VERSION} (generic effect keyframes)");
    } else if version == 30 {
        say!("upgraded the project to v{PROJECT_VERSION} (eq color controls)");
    } else {
        say!("upgraded the project to v{PROJECT_VERSION}");
    }
    for note in notes {
        say!("{note}");
    }
    say!("backup: {}", backup.display());
    for notice in HistoryReset::notices(&resets) {
        say!("{notice}");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::annotation::{Anchor, ClipPoint};
    use nle_core::edit::Histories;
    use nle_core::timeline::{Clip, Segment};
    use nle_core::{Actor, AnnotationKind, Provenance, Seconds};
    use serde_json::json;
    use std::path::PathBuf;

    fn v25_fixture(dir: &Path) -> (PathBuf, u32) {
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::testing::probe_video("10");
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
    fn a_v26_project_gains_the_defaulted_sync_flag() {
        let dir = tempfile::tempdir().unwrap();
        let mut value = serde_json::to_value(Project::new()).unwrap();
        value["version"] = json!(26);
        for track in value["sequences"][0]["timeline"]["tracks"]
            .as_array_mut()
            .expect("tracks")
        {
            track.as_object_mut().expect("track").remove("sync");
        }
        let path = dir.path().join("nile.json");
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        for track in value["sequences"][0]["timeline"]["tracks"]
            .as_array()
            .expect("tracks")
        {
            assert_eq!(track["sync"], json!(true));
        }
        assert!(path.with_extension("json.v26.bak").exists());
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
    fn migrate_refuses_an_unreadable_history_without_rewriting_project() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let before = std::fs::read(&path).unwrap();
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        // A directory where the history sidecar belongs cannot be read or reset.
        std::fs::create_dir(&sidecar).unwrap();

        let err = migrate(&path).unwrap_err().to_string();
        assert!(err.contains("history"), "{err}");
        assert_eq!(
            std::fs::read(&path).unwrap(),
            before,
            "a failed history plan left the project bytes untouched"
        );
        assert_eq!(version(&path), 25);
        assert!(
            !path.with_extension("json.v25.bak").exists(),
            "no backup was created for a refused migration"
        );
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
        assert_eq!(version(&real), 38, "the real file is migrated");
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
    #[test]
    fn a_v27_project_is_refused_with_a_rebuild_hint() {
        let dir = tempfile::tempdir().unwrap();
        let mut value = serde_json::to_value(Project::new()).unwrap();
        value["version"] = json!(27);
        let path = dir.path().join("nile.json");
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        let err = migrate(&path).unwrap_err().to_string();
        assert!(err.contains("v27"), "{err}");
        assert!(err.contains("rebuild"), "{err}");
    }
    #[test]
    fn a_v28_project_migrates_to_v38_with_generic_effect_keys() {
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::testing::probe_video("10");
        let (asset, _) = p.add_asset("/media/a.mp4".into(), probe).unwrap();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: vec![
                nle_core::timeline::Effect::Crop {
                    x: 0.0,
                    y: 0.0,
                    w: 100.0,
                    h: 100.0,
                    keys: vec![nle_core::timeline::CropKey::of(
                        Seconds::from_integer(1),
                        10.0,
                        10.0,
                        50.0,
                        50.0,
                        nle_core::timeline::Ease::Smoothstep,
                    )],
                    origin: Seconds::new(-1, 2),
                },
                nle_core::timeline::Effect::scale(80.0, 80.0),
            ],
            link: None,
        })];
        let path = dir.path().join("nile.json");
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(28);
        // A v31 history sidecar predates the generalized keyframe shape.
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":31,"stacks":{}}"#).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v28.bak").exists());
        let effects =
            &value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"];
        // The crop key keeps its flat generic shape (at/ease/params).
        let key = &effects[0]["Crop"]["keys"][0];
        assert_eq!(key["at"], "1/1");
        assert_eq!(key["x"], 10.0);
        assert_eq!(key["y"], 10.0);
        assert_eq!(key["w"], 50.0);
        assert_eq!(key["h"], 50.0);
        assert_eq!(key["ease"], "smoothstep");
        assert!(key.get("params").is_none(), "flat keyframe: {key}");
        // A static effect gains no keys and no origin.
        let scale = &effects[1]["Scale"];
        assert_eq!(scale["w"], 80.0);
        assert!(scale.get("keys").is_none(), "{scale}");
        assert!(scale.get("origin").is_none(), "{scale}");
        // The old history sidecar is backed up and reset, not replayed.
        assert!(!sidecar.exists());
        assert!(sidecar.with_extension("json.v31.bak").exists());
    }

    #[test]
    fn a_v29_project_migrates_to_v38_and_resets_a_v32_history_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let mut value = serde_json::to_value(Project::new()).unwrap();
        value["version"] = json!(29);
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":32,"stacks":{}}"#).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v29.bak").exists());
        assert!(!sidecar.exists(), "the v32 sidecar is reset");
        assert!(sidecar.with_extension("json.v32.bak").exists());
    }
    #[test]
    fn a_v30_project_gains_neutral_eq_colour_controls() {
        use nle_core::timeline::{Ease, Effect, EqKey, EqParams};
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::testing::probe_video("10");
        let (asset, _) = p.add_asset("/media/a.mp4".into(), probe).unwrap();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: vec![Effect::Eq {
                brightness: 0.2,
                contrast: 1.2,
                saturation: 0.9,
                temperature: 4000.0,
                tint: 0.3,
                highlights: -0.4,
                shadows: 0.5,
                keys: vec![EqKey::new(
                    Seconds::from_integer(1),
                    Ease::Smoothstep,
                    EqParams {
                        brightness: 0.4,
                        contrast: 1.1,
                        saturation: 0.8,
                        temperature: 5000.0,
                        tint: -0.2,
                        highlights: 0.1,
                        shadows: -0.3,
                    },
                )],
                origin: Seconds::from_integer(0),
            }],
            link: None,
        })];
        let path = dir.path().join("nile.json");
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(30);
        let eq = value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"]
            [0]["Eq"]
            .as_object_mut()
            .expect("eq");
        for field in ["temperature", "tint", "highlights", "shadows"] {
            assert!(eq.remove(field).is_some(), "v30 has no {field}");
            eq["keys"][0].as_object_mut().expect("key").remove(field);
        }
        // A v33 history sidecar predates the eq colour-control shape.
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":33,"stacks":{}}"#).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        let err = Project::load(&path).unwrap_err().to_string();
        assert!(err.contains("project version 30 is not supported"), "{err}");
        assert!(
            err.contains("v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 files become v38"),
            "{err}"
        );
        assert!(err.contains("nile project migrate"), "{err}");

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        let eq = &value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"]
            [0]["Eq"];
        assert_eq!(eq["brightness"], 0.2);
        assert_eq!(eq["contrast"], 1.2);
        assert_eq!(eq["saturation"], 0.9);
        assert_eq!(eq["temperature"], 6500.0);
        assert_eq!(eq["tint"], 0.0);
        assert_eq!(eq["highlights"], 0.0);
        assert_eq!(eq["shadows"], 0.0);
        let key = &eq["keys"][0];
        assert_eq!(key["brightness"], 0.4);
        assert_eq!(key["temperature"], 6500.0);
        assert_eq!(key["tint"], 0.0);
        assert_eq!(key["highlights"], 0.0);
        assert_eq!(key["shadows"], 0.0);
        assert!(path.with_extension("json.v30.bak").exists());
        assert!(!sidecar.exists());
        assert!(sidecar.with_extension("json.v33.bak").exists());
    }

    #[test]
    fn a_v32_project_migrates_to_v38_and_resets_a_v35_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(32);
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":35,"stacks":{}}"#).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        let err = Project::load(&path).unwrap_err().to_string();
        assert!(err.contains("project version 32 is not supported"), "{err}");
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v32.bak").exists());
        assert!(!sidecar.exists(), "the pre-v41 sidecar is reset");
        assert!(sidecar.with_extension("json.v35.bak").exists());
        Project::load(&path).expect("migrated v38 project loads");
        let out = cmd_project(&path, &ProjectCmd::Migrate);
        assert!(out.is_ok(), "a current project is a no-op");
        assert_eq!(Project::load(&path).unwrap().timeline, p.timeline);
    }

    #[test]
    fn a_v31_full_fade_gains_a_fresh_owner_on_migrate() {
        use nle_core::timeline::{Segment, Transition, TransitionKind, TransitionSource};
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::testing::probe_video("10");
        let (asset, _) = p.add_asset("/media/a.mp4".into(), probe).unwrap();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Transition(Transition {
            id: 2,
            dur: Seconds::from_integer(2),
            kind: TransitionKind::FadeBlack,
            a: TransitionSource::Clip {
                asset,
                src_in: Seconds::from_integer(0),
                src_out: Seconds::from_integer(2),
                effects: Vec::new(),
                owner: Some(1),
            },
            b: TransitionSource::Black,
        })];
        let path = dir.path().join("nile.json");
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(31);
        value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Transition"]["a"]["Clip"]
            .as_object_mut()
            .expect("clip side")
            .remove("owner");
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert_eq!(
            value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Transition"]["a"]["Clip"]
                ["owner"],
            json!(3),
            "the migrated span gets a fresh unique owner id"
        );
        Project::load(&path).expect("migrated v38 project loads and validates");
        assert!(path.with_extension("json.v31.bak").exists());
    }

    #[test]
    fn a_v34_project_migrates_to_v38_without_rewriting_effects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let p = Project::new();
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(34);
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v34.bak").exists());
        Project::load(&path).expect("migrated v38 project loads");
    }

    #[test]
    fn a_v35_project_migrates_to_v38_without_rewriting_effects() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let p = Project::new();
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(35);
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v35.bak").exists());
        Project::load(&path).expect("migrated v38 project loads");
    }
    #[test]
    fn a_v36_project_gains_luma_non_inverted_image_matte_options() {
        use nle_core::timeline::{
            Ease, Effect, ImageMatteChannel, ImageMatteKey, ImageMatteParams,
        };
        let dir = tempfile::tempdir().unwrap();
        let mut p = Project::new();
        p.fps = Some(Seconds::from_integer(30));
        let probe = nle_core::testing::probe_video("10");
        let (asset, _) = p.add_asset("/media/a.mp4".into(), probe).unwrap();
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
            id: 1,
            asset,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: vec![Effect::ImageMatte {
                path: "mask.png".into(),
                channel: ImageMatteChannel::Alpha,
                invert: true,
                keys: vec![ImageMatteKey::new(
                    Seconds::from_integer(1),
                    Ease::Linear,
                    ImageMatteParams {
                        path: "key.png".into(),
                        channel: ImageMatteChannel::Alpha,
                        invert: true,
                    },
                )],
                origin: Seconds::from_integer(0),
            }],
            link: None,
        })];
        let path = dir.path().join("nile.json");
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(36);
        let effect = &mut value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"]
            [0]["ImageMatte"];
        effect.as_object_mut().unwrap().remove("channel");
        effect.as_object_mut().unwrap().remove("invert");
        let key = &mut effect["keys"][0];
        key.as_object_mut().unwrap().remove("channel");
        key.as_object_mut().unwrap().remove("invert");
        let sidecar = Histories::sidecar_path(&path);
        std::fs::create_dir_all(sidecar.parent().unwrap()).unwrap();
        std::fs::write(&sidecar, r#"{"version":39,"stacks":{}}"#).unwrap();
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        let effect = &value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["effects"]
            [0]["ImageMatte"];
        assert_eq!(effect["channel"], "luma");
        assert_eq!(effect["invert"], false);
        assert_eq!(effect["keys"][0]["channel"], "luma");
        assert_eq!(effect["keys"][0]["invert"], false);
        assert!(path.with_extension("json.v36.bak").exists());
        assert!(!sidecar.exists());
        assert!(sidecar.with_extension("json.v39.bak").exists());
        Project::load(&path).expect("migrated v38 project loads");
    }

    #[test]
    fn migrate_bumps_revision_when_it_rewrites_or_clamps() {
        let dir = tempfile::tempdir().unwrap();
        let (path, _) = v25_fixture(dir.path());
        let mut value: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        value["revision"] = json!(5);
        value["sequences"][0]["timeline"]["tracks"][0]["segments"][0]["Clip"]["asset_out"] =
            json!("301/100");
        rewrite(&path, &value);

        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let migrated = Project::load(&path).unwrap();
        assert_eq!(migrated.revision, 6, "rewrite + clamp is one revision bump");
        let clip = match &migrated.timeline.video_track().unwrap().segments[0] {
            Segment::Clip(clip) => clip,
            other => panic!("expected a clip, got {other:?}"),
        };
        assert_eq!(clip.asset_out, Seconds::from_integer(3), "the clamp ran");

        let current = dir.path().join("current.json");
        let mut p = Project::new();
        p.revision = 9;
        p.save(&current).unwrap();
        cmd_project(&current, &ProjectCmd::Migrate).unwrap();
        assert_eq!(
            Project::load(&current).unwrap().revision,
            9,
            "a current-version no-op does not bump the revision"
        );
    }
    #[test]
    fn a_v37_project_migrates_to_v38_without_rewriting_body() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("nile.json");
        let p = Project::new();
        let mut value = serde_json::to_value(&p).unwrap();
        value["version"] = json!(37);
        std::fs::write(&path, serde_json::to_string_pretty(&value).unwrap()).unwrap();
        let err = Project::load(&path).unwrap_err().to_string();
        assert!(err.contains("project version 37 is not supported"), "{err}");
        cmd_project(&path, &ProjectCmd::Migrate).unwrap();
        let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(value["version"], json!(38));
        assert!(path.with_extension("json.v37.bak").exists());
        Project::load(&path).expect("migrated v38 project loads");
    }
}
