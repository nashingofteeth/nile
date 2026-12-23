use super::*;

#[test]
fn a_newer_job_schema_with_a_changed_field_shape_reports_version() {
    let (_dir, store) = store();
    let job = store
        .create(
            &project(),
            1,
            PathBuf::from("/tmp/x.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let path = store.job_dir(job.id).join(JOB_FILE);
    let mut text: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    text["version"] = serde_json::json!(JOB_VERSION + 1);
    text["state"] = serde_json::json!({"future_state": "bogus"});
    std::fs::write(&path, text.to_string()).unwrap();
    let error = store.get(job.id).expect_err("version must win");
    assert!(matches!(error, JobError::Version { .. }), "{error:?}");
    let recovery = store.recover().expect("recover skips it");
    assert_eq!(recovery.skipped.len(), 1);
    assert!(matches!(recovery.skipped[0], JobError::Version { .. }));
}

#[test]
fn removing_an_orphan_numeric_directory_is_not_found() {
    let (_dir, store) = store();
    let orphan = store.dir().join("99");
    std::fs::create_dir_all(&orphan).expect("orphan dir");
    std::fs::write(orphan.join("snapshot.tmp"), b"partial").unwrap();
    let error = store.remove(99).expect_err("no record names #99");
    assert!(matches!(error, JobError::NotFound(99)), "{error:?}");
    assert!(orphan.exists(), "the orphan directory is left untouched");
}

#[test]
fn the_sweep_does_not_delete_an_aliased_output() {
    let (dir, store) = store();
    let mut project = project();
    project.fps = Some(Seconds::from_integer(30));
    let renders = dir.path().join("renders");
    let sub = renders.join("sub");
    std::fs::create_dir_all(&sub).expect("subdir");
    let first = store
        .create(&project, 1, renders.join("out.mp4"), JobExport::default())
        .expect("create");
    let mut first = first;
    first.state = JobState::Done;
    store.update(&first).expect("update");
    let collision = partial_path(&first.output, first.id);
    let alias = sub.join("..").join(collision.file_name().unwrap());
    let second = store
        .create(&project, 1, alias, JobExport::default())
        .expect("create");
    std::fs::write(&collision, b"aliased deliverable").unwrap();
    let sweep = store.sweep_temps(&[first, second]);
    assert!(sweep.removed.is_empty(), "{:?}", sweep.removed);
    assert!(collision.exists(), "a .. alias still names the deliverable");
}

#[cfg(unix)]
#[test]
fn the_sweep_follows_a_symlinked_output_parent() {
    let (dir, store) = store();
    let mut project = project();
    project.fps = Some(Seconds::from_integer(30));
    let renders = dir.path().join("renders");
    std::fs::create_dir_all(&renders).expect("renders dir");
    let link = dir.path().join("linked");
    std::os::unix::fs::symlink(&renders, &link).expect("symlink");
    let first = store
        .create(&project, 1, renders.join("out.mp4"), JobExport::default())
        .expect("create");
    let mut first = first;
    first.state = JobState::Done;
    store.update(&first).expect("update");
    let collision = partial_path(&first.output, first.id);
    let alias = link.join(collision.file_name().unwrap());
    let second = store
        .create(&project, 1, alias, JobExport::default())
        .expect("create");
    std::fs::write(&collision, b"symlinked deliverable").unwrap();
    let sweep = store.sweep_temps(&[first, second]);
    assert!(sweep.removed.is_empty(), "{:?}", sweep.removed);
    assert!(collision.exists(), "a symlinked parent alias is protected");
}
