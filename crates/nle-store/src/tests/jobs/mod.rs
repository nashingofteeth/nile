use super::*;

const NEXT_ID_FILE: &str = ".next-id";

mod hardening;
use std::path::Path;

use nle_core::Seconds;
use nle_core::project::{Project, ProjectError};
use nle_core::timeline::{Clip, Segment};

fn project() -> Project {
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project
}

fn store() -> (tempfile::TempDir, JobStore) {
    let dir = tempfile::tempdir().expect("tempdir");
    let path = dir.path().join("nile.json");
    Project::new().save(&path).expect("save project");
    (dir, JobStore::at(&path))
}

#[test]
fn a_job_round_trips_with_its_snapshot() {
    let (_dir, store) = store();
    let mut project = project();
    project.revision = 7;
    project.add_sequence("Second", None, None).unwrap();
    let job = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/out.mp4"),
            JobExport {
                preset: ExportPreset::Max,
                crf: Some(19),
                encoder_preset: Some("medium".into()),
            },
        )
        .expect("create");
    assert_eq!(job.id, 1);
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(job.revision, 7);
    assert_eq!(store.get(1).unwrap().as_ref(), Some(&job));
    assert_eq!(store.list().unwrap(), vec![job.clone()]);
    // The snapshot is a full project, not a pointer at the live file.
    let snapshot = store.load_snapshot(&job).expect("snapshot");
    assert_eq!(snapshot.revision, 7);
    assert_eq!(snapshot.sequences.len(), 2);
    // Ids never repeat, even after the first job is terminal.
    let second = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/two.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!(second.id, 2);
}

// The snapshot is a project file. Writing it raw would queue a job whose
// `load_snapshot` refuses, so `create` validates (and clamps a copy) first —
// the same gate `Document::save` puts in front of every persisted project.
#[test]
fn create_refuses_a_project_that_would_not_load() {
    let (_dir, store) = store();
    let mut project = project();
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: 999,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(1),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];

    let err = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/bad.mp4"),
            JobExport::default(),
        )
        .expect_err("an unpooled asset must not be queued");
    assert!(
        matches!(err, JobError::Project(ProjectError::Asset(999, _))),
        "{err}"
    );
    assert!(store.list().unwrap().is_empty(), "no record was written");
    assert!(
        !store.job_dir(1).exists(),
        "a refused snapshot leaves no job directory"
    );
}

// `validate` checks a clip's source *span*, not its bounds, so a clip that
// reads past the asset is structurally valid but not loadable after a clamp.
// `create` must repair the copy it writes, exactly like `Document::save`.
#[test]
fn create_clamps_a_snapshot_that_reads_past_its_media() {
    let (_dir, store) = store();
    let mut project = project();
    let probe = nle_core::testing::probe_video("10");
    let (asset, _) = project
        .add_asset("/media/red.mp4".into(), probe)
        .expect("asset");
    project.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset,
        asset_in: Seconds::from_integer(8),
        asset_out: Seconds::from_integer(12),
        speed: Seconds::from_integer(1),
        effects: Vec::new(),
        link: None,
    })];
    project.validate().expect("a span past EOF is valid");

    let job = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/clamped.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let snapshot = store.load_snapshot(&job).expect("snapshot");
    match &snapshot.timeline.video_track().unwrap().segments[..] {
        [Segment::Clip(c)] => {
            assert_eq!(c.asset_out, Seconds::from_integer(10), "clamped to EOF");
        }
        other => panic!("expected the clamped clip, got {other:?}"),
    }
}

#[test]
fn recovery_keeps_queued_and_interrupts_running() {
    let (_dir, store) = store();
    let project = project();
    let queued = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/q.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let running = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/r.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let mut running = running;
    running.state = JobState::Running;
    running.started_at = Some(1);
    store.update(&running).expect("update");

    let recovered = store.recover().expect("recover");
    assert_eq!(recovered.jobs.len(), 2);
    assert_eq!(recovered.jobs[0].state, JobState::Queued);
    assert_eq!(recovered.jobs[1].state, JobState::Interrupted);
    assert_eq!(recovered.interrupted.len(), 1, "only the flipped record");
    assert_eq!(recovered.interrupted[0].id, running.id);
    assert!(recovered.jobs[1].finished_at.is_some());
    assert!(
        recovered.jobs[1]
            .error
            .as_deref()
            .unwrap()
            .contains("stopped")
    );
    assert!(recovered.skipped.is_empty());
    // A second recovery is a no-op: interrupted is terminal, so it must
    // not be reported as a *new* interruption.
    let again = store.recover().expect("recover again");
    assert_eq!(again.jobs, recovered.jobs);
    assert!(again.interrupted.is_empty());
    assert_eq!(
        store.get(queued.id).unwrap().unwrap().state,
        JobState::Queued
    );
}

#[test]
fn a_newer_job_schema_is_rejected_not_misread() {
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
    // A newer record may add fields; the version error must win over a
    // generic unknown-field parse error.
    text["future_field"] = serde_json::json!(true);
    std::fs::write(&path, text.to_string()).unwrap();
    let error = store.get(job.id).expect_err("version differs");
    assert!(matches!(error, JobError::Version { .. }), "{error:?}");
    assert!(error.to_string().contains("delete the job directory"));
    // The queue skips it instead of failing every other job.
    assert!(store.list().unwrap().is_empty());
    let recovery = store.recover().expect("recover skips it");
    assert!(recovery.jobs.is_empty());
    assert_eq!(recovery.skipped.len(), 1);
    assert!(store.job_dir(job.id).exists(), "the directory is kept");

    // The previous schema version is refused too (no silent old-record read).
    text["version"] = serde_json::json!(JOB_VERSION - 1);
    std::fs::write(&path, text.to_string()).unwrap();
    let old = store.get(job.id).expect_err("old version differs");
    assert!(
        matches!(
            old,
            JobError::Version { found, supported: JOB_VERSION, .. } if found == JOB_VERSION - 1
        ),
        "{old:?}"
    );
    assert!(old.to_string().contains("delete the job directory"));
}

#[test]
fn recovery_skips_a_corrupt_record_and_keeps_it_on_disk() {
    let (_dir, store) = store();
    let project = project();
    let good = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/good.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let corrupt = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/bad.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let path = store.job_dir(corrupt.id).join(JOB_FILE);
    std::fs::write(&path, "{ not json").unwrap();

    let recovery = store.recover().expect("recover");
    assert_eq!(recovery.jobs.len(), 1);
    assert_eq!(recovery.jobs[0].id, good.id);
    assert_eq!(recovery.skipped.len(), 1);
    assert!(store.job_dir(corrupt.id).exists());
    assert_eq!(store.list().unwrap().len(), 1, "list also skips it");
}

#[test]
fn removing_a_job_deletes_its_directory() {
    let (_dir, store) = store();
    let job = store
        .create(
            &project(),
            1,
            PathBuf::from("/tmp/rm.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert!(store.job_dir(job.id).exists());
    store.remove(job.id).expect("remove");
    assert!(!store.job_dir(job.id).exists());
    assert!(store.get(job.id).unwrap().is_none());
    assert!(matches!(
        store.remove(job.id).expect_err("already gone"),
        JobError::NotFound(_)
    ));
}

/// Create a job, then stamp the fields retention reads.
fn aged(
    store: &JobStore,
    project: &Project,
    state: JobState,
    created_at: u64,
    finished_at: Option<u64>,
) -> JobRecord {
    let mut job = store
        .create(
            project,
            1,
            PathBuf::from(format!("/tmp/{created_at}.mp4")),
            JobExport::default(),
        )
        .expect("create");
    job.state = state;
    job.created_at = created_at;
    job.finished_at = finished_at;
    store.update(&job).expect("update");
    job
}

#[test]
fn retention_prunes_only_terminal_jobs_beyond_the_keep_count() {
    let (_dir, store) = store();
    let project = project();
    let oldest_done = aged(&store, &project, JobState::Done, 100, Some(110));
    let queued = aged(&store, &project, JobState::Queued, 200, None);
    let running = aged(&store, &project, JobState::Running, 300, None);
    let failed = aged(&store, &project, JobState::Failed, 400, Some(420));
    let newest_done = aged(&store, &project, JobState::Cancelled, 500, Some(510));
    let jobs = vec![
        oldest_done.clone(),
        queued.clone(),
        running.clone(),
        failed.clone(),
        newest_done.clone(),
    ];

    // Newest terminal first: cancelled (id 5), failed (id 4), done (id 1).
    assert_eq!(prune_plan(&jobs, 2, None, 1_000), vec![oldest_done.id]);
    assert_eq!(
        prune_plan(&jobs, 1, None, 1_000),
        vec![oldest_done.id, failed.id]
    );
    assert_eq!(
        prune_plan(&jobs, 0, None, 1_000),
        vec![oldest_done.id, failed.id, newest_done.id],
        "oldest first"
    );

    // A live job is not a candidate however small `keep` is.
    for keep in 0..=3 {
        let pruned = prune_plan(&jobs, keep, None, 1_000);
        assert!(
            !pruned.contains(&queued.id),
            "queued job pruned: {pruned:?}"
        );
        assert!(
            !pruned.contains(&running.id),
            "running job pruned: {pruned:?}"
        );
    }
}

#[test]
fn retention_age_uses_the_finish_time_then_creation_and_keeps_the_newest() {
    let now = 100 * DAY_SECS;
    let (_dir, store) = store();
    let project = project();
    let ten_days = aged(
        &store,
        &project,
        JobState::Done,
        now - 40 * DAY_SECS,
        Some(now - 10 * DAY_SECS),
    );
    let thirty_days = aged(
        &store,
        &project,
        JobState::Failed,
        now - 30 * DAY_SECS,
        None,
    );
    let one_day = aged(
        &store,
        &project,
        JobState::Cancelled,
        now - 90 * DAY_SECS,
        Some(now - DAY_SECS),
    );
    let jobs = vec![ten_days.clone(), thirty_days.clone(), one_day.clone()];

    // `keep` protects the newest terminal job; age prunes the rest.
    assert_eq!(
        prune_plan(&jobs, 1, Some(7), now),
        vec![thirty_days.id, ten_days.id]
    );
    // An age-only window never prunes inside the keep window.
    assert_eq!(prune_plan(&jobs, 3, Some(7), now), Vec::<u64>::new());
    // A job that never started is aged by its creation time.
    assert_eq!(prune_plan(&jobs, 0, Some(20), now), vec![thirty_days.id]);
    // Zero days means "strictly older than now", oldest first.
    assert_eq!(
        prune_plan(&jobs, 0, Some(0), now),
        vec![thirty_days.id, ten_days.id, one_day.id]
    );
}

#[test]
fn equal_retention_times_break_the_tie_by_id() {
    let now = 1_000;
    let (_dir, store) = store();
    let project = project();
    let first = aged(&store, &project, JobState::Done, 100, Some(900));
    let second = aged(&store, &project, JobState::Done, 100, Some(900));
    let jobs = vec![first.clone(), second.clone()];
    assert_eq!(prune_plan(&jobs, 1, None, now), vec![first.id]);
    assert_eq!(prune_plan(&jobs, 0, None, now), vec![first.id, second.id]);
}

#[test]
fn batch_ids_are_validated_newtypes() {
    for valid in [
        "a",
        "review-7",
        "nightly_2026.1",
        &"x".repeat(BatchId::MAX_LEN),
    ] {
        let id = BatchId::parse(valid).expect(valid);
        assert_eq!(id.as_str(), valid);
        assert_eq!(
            serde_json::from_str::<BatchId>(&serde_json::to_string(&id).unwrap()).unwrap(),
            id
        );
    }
    for invalid in [
        "",
        "with space",
        "slash/path",
        "colon:lane",
        "line\nbreak",
        &"x".repeat(BatchId::MAX_LEN + 1),
    ] {
        assert!(BatchId::parse(invalid).is_err(), "{invalid:?}");
        assert!(
            serde_json::from_str::<BatchId>(&serde_json::to_string(invalid).unwrap()).is_err(),
            "wire decode refused {invalid:?}"
        );
    }
    assert!("review-7".parse::<BatchId>().is_ok());
}

#[test]
fn create_in_batch_records_the_batch_and_omits_it_when_absent() {
    let (_dir, store) = store();
    let project = project();
    let batch = BatchId::parse("review-7").expect("batch");
    let plain = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/plain.mp4"),
            JobExport::default(),
        )
        .expect("plain");
    let grouped = store
        .create_in_batch(
            &project,
            1,
            PathBuf::from("/tmp/grouped.mp4"),
            JobExport::default(),
            Some(batch.clone()),
        )
        .expect("grouped");
    assert_eq!(plain.batch, None);
    assert_eq!(grouped.batch.as_ref(), Some(&batch));
    assert_eq!(store.get(grouped.id).unwrap().unwrap().batch, Some(batch));

    let plain_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(store.job_dir(plain.id).join(JOB_FILE)).unwrap(),
    )
    .unwrap();
    assert!(plain_json.get("batch").is_none(), "{plain_json}");
    let grouped_json: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(store.job_dir(grouped.id).join(JOB_FILE)).unwrap(),
    )
    .unwrap();
    assert_eq!(grouped_json["batch"], "review-7");
    assert_eq!(grouped_json["version"], JOB_VERSION);
}

fn aged_in_batch(
    store: &JobStore,
    project: &Project,
    state: JobState,
    created_at: u64,
    finished_at: Option<u64>,
    batch: Option<BatchId>,
) -> JobRecord {
    let mut job = store
        .create_in_batch(
            project,
            1,
            PathBuf::from(format!("/tmp/batch-{created_at}.mp4")),
            JobExport::default(),
            batch,
        )
        .expect("create");
    job.state = state;
    job.created_at = created_at;
    job.finished_at = finished_at;
    store.update(&job).expect("update");
    job
}

#[test]
fn retention_in_batch_counts_and_prunes_only_that_batch() {
    let now = 1_000;
    let (_dir, store) = store();
    let project = project();
    let alpha = BatchId::parse("alpha").expect("alpha");
    let beta = BatchId::parse("beta").expect("beta");
    let a1 = aged_in_batch(
        &store,
        &project,
        JobState::Done,
        100,
        Some(200),
        Some(alpha.clone()),
    );
    let a2 = aged_in_batch(
        &store,
        &project,
        JobState::Done,
        300,
        Some(400),
        Some(alpha.clone()),
    );
    let b1 = aged_in_batch(
        &store,
        &project,
        JobState::Done,
        500,
        Some(600),
        Some(beta.clone()),
    );
    let plain = aged_in_batch(&store, &project, JobState::Done, 700, Some(800), None);
    let jobs = vec![a1.clone(), a2.clone(), b1.clone(), plain.clone()];

    let keep_one = prune_plan_in_batch(&jobs, 1, None, now, Some(&alpha));
    assert_eq!(keep_one, vec![a1.id], "keep counts within the batch");
    assert_eq!(
        prune_plan_in_batch(&jobs, 0, None, now, Some(&beta)),
        vec![b1.id],
        "other batches and ungrouped jobs are untouched"
    );
    assert_eq!(
        prune_plan_in_batch(&jobs, 0, None, now, None),
        vec![a1.id, a2.id, b1.id, plain.id],
        "no batch filter keeps the old whole-queue plan"
    );
}

#[test]
fn the_startup_sweep_removes_only_stale_render_temps() {
    let (dir, store) = store();
    let project = project();
    let renders = dir.path().join("renders");
    std::fs::create_dir_all(&renders).expect("renders dir");
    let output = |name: &str| renders.join(name);

    let done = store
        .create(&project, 1, output("done.mp4"), JobExport::default())
        .expect("create");
    let mut done = done;
    done.state = JobState::Done;
    store.update(&done).expect("update");
    let queued = store
        .create(&project, 1, output("queued.mp4"), JobExport::default())
        .expect("create");
    let running = store
        .create(&project, 1, output("running.mp4"), JobExport::default())
        .expect("create");
    let mut running = running;
    running.state = JobState::Running;
    store.update(&running).expect("update");

    let done_temp = partial_path(&done.output, done.id);
    let done_copy = copy_path(&done.output, done.id);
    let queued_temp = partial_path(&queued.output, queued.id);
    let queued_copy = copy_path(&queued.output, queued.id);
    let running_temp = partial_path(&running.output, running.id);
    let running_copy = copy_path(&running.output, running.id);
    std::fs::write(&done_temp, b"crashed render").unwrap();
    std::fs::write(&done_copy, b"crashed staged copy").unwrap();
    std::fs::write(&queued_temp, b"queued").unwrap();
    std::fs::write(&queued_copy, b"queued copy").unwrap();
    std::fs::write(&running_temp, b"live").unwrap();
    std::fs::write(&running_copy, b"live copy").unwrap();
    std::fs::write(&done.output, b"deliverable").unwrap();
    let unexplained = renders.join(".unknown.job99.mp4");
    std::fs::write(&unexplained, b"no record names me").unwrap();
    let not_a_temp = renders.join(".notes.txt");
    std::fs::write(&not_a_temp, b"keep").unwrap();

    let sweep = store.sweep_temps(&[done.clone(), queued.clone(), running.clone()]);
    assert_eq!(sweep.removed, vec![done_temp.clone(), done_copy.clone()]);
    assert!(sweep.failed.is_empty(), "{:?}", sweep.failed);
    assert!(!done_temp.exists(), "a terminal render temp is removed");
    assert!(!done_copy.exists(), "a terminal staged copy is removed");
    assert!(queued_temp.exists(), "a queued temp is untouched");
    assert!(queued_copy.exists(), "a queued staged copy is untouched");
    assert!(running_temp.exists(), "a running temp is untouched");
    assert!(running_copy.exists(), "a running staged copy is untouched");
    assert!(done.output.exists(), "the deliverable is untouched");
    assert!(unexplained.exists(), "no record explains it, so keep it");
    assert!(not_a_temp.exists());
}

#[test]
fn the_sweep_never_deletes_a_path_that_is_another_records_output() {
    let (dir, store) = store();
    let mut project = project();
    project.fps = Some(Seconds::from_integer(30));
    let first = store
        .create(
            &project,
            1,
            dir.path().join("out.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let mut first = first;
    first.state = JobState::Done;
    store.update(&first).expect("update");
    // A hand-made collision: the second job delivers exactly the first
    // job's hidden temp name.
    let collision = partial_path(&first.output, first.id);
    let second = store
        .create(&project, 1, collision.clone(), JobExport::default())
        .expect("create");
    std::fs::write(&collision, b"a real deliverable").unwrap();

    let sweep = store.sweep_temps(&[first, second]);
    assert!(sweep.removed.is_empty(), "{:?}", sweep.removed);
    assert!(
        collision.exists(),
        "another record's output is a deliverable"
    );
}

#[test]
fn removing_the_highest_id_does_not_recycle_it() {
    let (_dir, store) = store();
    let project = project();
    let first = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/one.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!(first.id, 1);
    store.remove(first.id).expect("remove");
    let second = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/two.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!(second.id, 2, "a removed id is not reused");
    store.remove(second.id).expect("remove");
    let third = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/three.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!(third.id, 3);
}

#[test]
fn an_upgraded_store_advances_the_marker_when_the_highest_id_is_removed() {
    let (_dir, store) = store();
    let project = project();
    let first = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/one.mp4"),
            JobExport::default(),
        )
        .expect("create");
    let second = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/two.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!((first.id, second.id), (1, 2));
    // Simulate a project written before `.next-id` existed: only the
    // directories carry the high-water mark. Removing the highest id must
    // still advance it, or the next create recycles 2.
    std::fs::remove_file(store.dir().join(NEXT_ID_FILE)).expect("remove marker");
    store.remove(second.id).expect("remove");
    assert_eq!(store.next_id().expect("next id"), 3);
    let third = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/three.mp4"),
            JobExport::default(),
        )
        .expect("create");
    assert_eq!(third.id, 3, "an upgraded store does not recycle ids");
}

#[test]
fn a_corrupt_high_water_mark_is_an_error_not_a_rebuild() {
    let (_dir, store) = store();
    let project = project();
    let job = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/one.mp4"),
            JobExport::default(),
        )
        .expect("create");
    for text in ["not a number\n", "0\n", "-1\n", "\n"] {
        std::fs::write(store.dir().join(NEXT_ID_FILE), text).expect("write marker");
        let error = store
            .create(
                &project,
                1,
                PathBuf::from("/tmp/two.mp4"),
                JobExport::default(),
            )
            .expect_err("corrupt marker");
        assert!(
            matches!(error, JobError::NextId { .. }),
            "{text:?}: {error:?}"
        );
        assert!(error.to_string().contains("high-water"), "{error}");
        // Removal needs a trustworthy marker too: deleting without one
        // could recycle the id.
        let error = store.remove(job.id).expect_err("corrupt marker");
        assert!(
            matches!(error, JobError::NextId { .. }),
            "{text:?}: {error:?}"
        );
    }
    // Repairing the marker recovers the store without a directory scan.
    std::fs::write(store.dir().join(NEXT_ID_FILE), "2\n").expect("repair");
    assert!(store.get(job.id).expect("get").is_some());
    let next = store
        .create(
            &project,
            1,
            PathBuf::from("/tmp/two.mp4"),
            JobExport::default(),
        )
        .expect("create after repair");
    assert_eq!(next.id, 2);
}

#[test]
fn partial_path_keeps_the_extension_and_is_hidden() {
    let out = Path::new("/tmp/show.mp4");
    assert_eq!(partial_path(out, 7), Path::new("/tmp/.show.job7.mp4"));
    assert_eq!(
        partial_path(Path::new("/tmp/noext"), 2).extension(),
        Some("mp4".as_ref())
    );
    assert_eq!(
        copy_path(out, 7),
        Path::new("/tmp/.show.job7.mp4.copy"),
        "the staged copy stays hidden beside the render temp"
    );
}

#[test]
fn progress_reports_a_clamped_fraction() {
    assert_eq!(JobProgress::default().fraction(), 0.0);
    assert_eq!(
        JobProgress {
            done: 50,
            total: 100
        }
        .fraction(),
        0.5
    );
    assert_eq!(
        JobProgress {
            done: 200,
            total: 100
        }
        .fraction(),
        1.0
    );
}
