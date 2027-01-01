//! The expert kit's public contract: context, drafts, stores and the fake.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use nle_core::{
    Action, Actor, Anchor, ClipPoint, EvidenceBundle, EvidenceDiff, EvidenceProvenance,
    EvidenceRefs, Expectation, IntentExpectation, IntentState, PlayheadEvidence, Seconds,
};
use nle_expert_kit::{
    ArtifactStore, CapabilityError, Case, CaseState, CaseStore, CertificationFailure,
    CertificationReport, CertificationStep, ContextError, ExpertContext, FakeNile, Manifest,
    RunOutput, RunRecord, RunStatus, StoreError, apply_built, begin_run, load_certification,
    save_certification,
};
use nle_protocol::{ClientError, REVISION_CONFLICT, RevisionConflict, RpcError};
use serde_json::json;

static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new() -> Self {
        let path = std::env::temp_dir().join(format!(
            "nile-expert-kit-{}-{}",
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path).expect("temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn manifest(requires: &[&str]) -> Manifest {
    serde_json::from_value(json!({
        "schema": "nile.expert/1",
        "name": "clip",
        "version": "0.1.0",
        "entrypoints": {"cli": "clipgen", "skill": "skill/SKILL.md"},
        "protocol": {"min": 5, "requires": requires},
        "permissions": {"state": "experts/clip"}
    }))
    .expect("manifest")
}

fn conflict(error: &ContextError) -> RevisionConflict {
    match error {
        ContextError::Client(ClientError::Server(RpcError { code, data, .. })) => {
            assert_eq!(*code, REVISION_CONFLICT, "{error:?}");
            serde_json::from_value(data.clone().expect("conflict data")).expect("conflict shape")
        }
        other => panic!("expected a revision conflict, got {other:?}"),
    }
}

#[test]
fn a_context_refuses_a_manifest_the_server_cannot_satisfy() {
    let dir = TempDir::new();
    let error = ExpertContext::from_handler(
        manifest(&["intent.*", "not.real.*"]),
        dir.path(),
        FakeNile::new(1),
    )
    .expect_err("a missing capability must refuse the session");
    assert!(
        matches!(
            error,
            ContextError::Capability(CapabilityError::Missing { .. })
        ),
        "{error:?}"
    );
    assert!(
        !dir.path().join("experts").exists(),
        "a capability refusal must not create the expert workspace or cases"
    );
}

#[test]
fn a_context_records_identity_and_refreshes_the_revision() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake.clone())
            .expect("context");
    let root = fs::canonicalize(dir.path()).expect("canonical root");

    assert_eq!(context.manifest().name, "clip");
    assert_eq!(context.actor(), &Actor::Agent("clip/0.1.0".into()));
    assert_eq!(context.revision(), 7);
    assert_eq!(context.project_root(), root);
    assert_eq!(context.workspace(), root.join("experts/clip"));

    assert_eq!(fake.bump(), 8);
    assert_eq!(context.refresh().expect("refresh").revision, 8);
    assert_eq!(context.revision(), 8);
    assert_eq!(context.hello().expect("hello alias").revision, 8);
}

#[test]
fn a_draft_proposes_previews_and_applies_directly() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake.clone())
            .expect("context");
    let artifact = context
        .artifacts()
        .put("frame", "artifacts/frame.ppm", b"hello")
        .expect("artifact");
    let expectation = IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        expect: Expectation::Cam {
            asset: Some(1),
            group: None,
            tolerance_frames: 0,
        },
    };
    let draft = context
        .draft(1, "Cut the opener")
        .brief("keep the best take")
        .payload(json!({"candidate": 2}))
        .action(Action::Split { track: 0, at: 1.0 })
        .expectation(expectation.clone())
        .artifact(artifact.clone());
    assert_eq!(draft.built_at(), 7);

    let intent = context.propose(draft).expect("propose");
    assert_eq!(intent.id, 1);
    assert_eq!(intent.expert, "clip");
    assert_eq!(intent.expert_version, "0.1.0");
    assert_eq!(intent.actor, Actor::Agent("clip/0.1.0".into()));
    assert_eq!(intent.base_revision, 7);
    assert_eq!(intent.brief, "keep the best take");
    assert_eq!(intent.payload, json!({"candidate": 2}));
    assert_eq!(intent.actions.len(), 1);
    assert_eq!(intent.expectations, vec![expectation]);
    assert_eq!(intent.artifacts, vec![artifact]);
    assert_eq!(intent.state, IntentState::Proposed);

    let list = context.intents(Some(1)).expect("list");
    assert_eq!(list.intents.len(), 1);
    assert_eq!(list.intents[0].id, 1);
    assert_eq!(list.intents[0].actions, 1);
    assert_eq!(context.intent(1).expect("get"), intent);
    assert!(context.preview_intent(1).expect("preview").outcome.changed);

    let applied = context.apply_intent(1).expect("direct apply");
    assert_eq!(applied.intent.state, IntentState::Applied);
    assert_eq!(applied.outcome.revision, 8);
    assert_eq!(context.revision(), 8);
    assert_eq!(
        context.intent(1).expect("get applied").state,
        IntentState::Applied
    );
}

#[test]
fn a_stale_revision_refuses_apply_until_a_fresh_proposal() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake.clone())
            .expect("context");

    let draft = context.draft(1, "First");
    let intent = context.propose(draft).expect("propose");
    fake.bump();

    let stale = conflict(&context.apply_intent(intent.id).expect_err("stale request"));
    assert_eq!(stale.expected, 7);
    assert_eq!(stale.actual, 8);

    assert_eq!(context.refresh().expect("refresh").revision, 8);
    let stale_intent = conflict(
        &context
            .apply_intent(intent.id)
            .expect_err("the intent's own baseline is stale"),
    );
    assert_eq!(stale_intent.expected, 7);
    assert_eq!(stale_intent.actual, 8);
    assert_eq!(stale_intent.intent, Some(intent.id));

    let draft = context.draft(1, "Second");
    let fresh = context.propose(draft).expect("fresh proposal");
    assert_eq!(fresh.base_revision, 8);
    let applied = context.apply_intent(fresh.id).expect("apply");
    assert_eq!(applied.outcome.revision, 9);
    assert_eq!(context.revision(), 9);
}

#[test]
fn fake_preview_refuses_a_stale_baseline() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake.clone())
            .expect("context");
    let intent = context
        .propose(context.draft(1, "stale preview"))
        .expect("propose");
    assert!(
        context
            .preview_intent(intent.id)
            .expect("fresh preview")
            .outcome
            .changed
    );

    fake.bump();
    let stale = conflict(
        &context
            .preview_intent(intent.id)
            .expect_err("stale preview"),
    );
    assert_eq!(stale.expected, 7);
    assert_eq!(stale.actual, 8);
    assert_eq!(stale.intent, Some(intent.id));

    assert_eq!(context.refresh().expect("refresh").revision, 8);
    let fresh = context
        .propose(context.draft(1, "fresh preview"))
        .expect("fresh proposal");
    assert!(
        context
            .preview_intent(fresh.id)
            .expect("fresh preview")
            .outcome
            .changed
    );
}

#[test]
fn artifacts_are_written_atomically_and_fingerprinted() {
    let dir = TempDir::new();
    let store = ArtifactStore::open(dir.path()).expect("artifact store");

    let first = store
        .put("frame", "artifacts/frame.ppm", b"hello")
        .expect("put");
    assert_eq!(first.name, "frame");
    assert_eq!(first.path, "artifacts/frame.ppm");
    assert_eq!(first.bytes, 5);
    assert_eq!(first.hash, "a430d84680aabd0b");
    assert_eq!(
        store.read("artifacts/frame.ppm").expect("read"),
        b"hello".to_vec()
    );
    assert!(store.verify(&first).expect("verify"));

    let second = store
        .put("frame", "artifacts/frame.ppm", b"world")
        .expect("overwrite");
    assert_ne!(second.hash, first.hash);
    assert!(!store.verify(&first).expect("old ref is stale"));
    assert!(store.verify(&second).expect("new ref matches"));
    let leftovers = fs::read_dir(dir.path().join("artifacts"))
        .expect("dir")
        .filter_map(Result::ok)
        .any(|entry| entry.file_name().to_string_lossy().ends_with(".tmp"));
    assert!(!leftovers, "a temporary file was left behind");
}

#[test]
fn artifact_paths_cannot_escape_the_workspace() {
    let dir = TempDir::new();
    let store = ArtifactStore::open(dir.path()).expect("artifact store");
    for path in ["../outside.txt", "/tmp/outside.txt", "a/../../outside.txt"] {
        assert!(store.put("bad", path, b"x").is_err(), "{path} was accepted");
    }

    #[cfg(unix)]
    {
        let outside = TempDir::new();
        std::os::unix::fs::symlink(outside.path(), dir.path().join("escape")).expect("dir link");
        assert!(store.put("bad", "escape/x.txt", b"x").is_err());

        let target = outside.path().join("secret.txt");
        fs::write(&target, b"secret").expect("outside file");
        std::os::unix::fs::symlink(&target, dir.path().join("link.txt")).expect("file link");
        assert!(store.read("link.txt").is_err());
        assert!(store.put("bad", "link.txt", b"x").is_err());
    }
}

#[test]
fn the_case_registry_round_trips() {
    let dir = TempDir::new();
    let store = CaseStore::open(dir.path()).expect("case store");

    let first = store
        .add(Case::new("b1", "First", CaseState::Open).with_data(json!({"note": "x"})))
        .expect("add first");
    assert!(first.created > 0);
    assert_eq!(first.created, first.updated);
    store
        .add(Case::new("a1", "Second", CaseState::Unresolved))
        .expect("add second");

    let loaded = store.get("b1").expect("get");
    assert_eq!(loaded.data, json!({"note": "x"}));
    let ids: Vec<String> = store
        .list()
        .expect("list")
        .into_iter()
        .map(|case| case.id)
        .collect();
    assert_eq!(ids, ["a1", "b1"]);

    let mut changed = loaded.clone();
    changed.title = "First, addressed".into();
    changed.state = CaseState::Addressed;
    let updated = store.update(changed).expect("update");
    assert_eq!(updated.created, first.created);
    assert_eq!(updated.state, CaseState::Addressed);
    assert_eq!(
        store.get("b1").expect("get updated").title,
        "First, addressed"
    );

    assert!(matches!(
        store.add(Case::new("b1", "duplicate", CaseState::Open)),
        Err(StoreError::Exists(_))
    ));
    assert!(matches!(
        store.update(Case::new("missing", "x", CaseState::Open)),
        Err(StoreError::NotFound(_))
    ));
    assert!(
        store
            .add(Case::new("../evil", "x", CaseState::Open))
            .is_err()
    );
    assert!(store.add(Case::new("a/b", "x", CaseState::Open)).is_err());

    fs::write(
        dir.path().join("cases/alias.json"),
        serde_json::to_vec(&json!({"id": "other", "title": "mismatch"})).expect("json"),
    )
    .expect("write alias");
    assert!(store.list().is_err(), "a file must not lie about its id");
}

#[cfg(unix)]
#[test]
fn case_list_refuses_a_symlinked_case_file() {
    let dir = TempDir::new();
    let outside = TempDir::new();
    let store = CaseStore::open(dir.path()).expect("case store");
    let target = outside.path().join("evil.json");
    fs::write(
        &target,
        serde_json::to_vec(&json!({"id": "evil", "title": "linked"})).expect("json"),
    )
    .expect("write target");
    std::os::unix::fs::symlink(&target, dir.path().join("cases/evil.json")).expect("symlink");
    let error = store
        .list()
        .expect_err("a symlinked case must refuse instead of disappearing");
    assert!(matches!(error, StoreError::Invalid(_)), "{error:?}");
    assert!(error.to_string().contains("evil.json"), "{error}");
}

#[test]
fn a_certification_report_round_trips_and_explains_failures() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake).expect("context");
    let bundle = sample_evidence();
    let mut run = begin_run(&context, "fixture acceptance", Some(1)).expect("begin run");
    run.record_evidence(bundle.provenance.intent, bundle.clone());
    run.add_output(RunOutput {
        label: "clip_01:9x16".into(),
        intent: bundle.provenance.intent,
        sequence: Some(2),
        state: IntentState::Applied,
        data: json!({"aspect": "9x16"}),
    });
    run.finish(RunStatus::Applied, 8).expect("finish run");
    let mut failed_run = begin_run(&context, "failure fixture", Some(1)).expect("begin failed run");
    failed_run
        .finish(RunStatus::Failed, 7)
        .expect("finish failed run");

    let mut report = CertificationReport::new("clip", "0.1.0", "fixture acceptance", 7);
    report.pass("inspect", "r7 · 1 sequence");
    report.pass("propose", "intent #1 (2 expectations)");
    report.pass("review", "2 expectations pass");
    report.pass("apply", "intent #1 -> sequence 2");
    report.pass("record", "runs/1.json + certifications/1.json");
    report.evidence.push(bundle);
    report.final_revision = 8;
    report.run_path = Some(run.path());
    report.run = Some(run.record().clone());
    assert!(report.seal());
    let artifact =
        save_certification(context.artifacts(), run.id(), &report).expect("save certification");
    assert_eq!(artifact.path, "certifications/1.json");
    let loaded = load_certification(context.artifacts(), run.id()).expect("load certification");
    assert_eq!(loaded, report);

    let mut failed = CertificationReport::new("clip", "0.1.0", "failure fixture", 7);
    failed.pass("inspect", "r7 · 1 sequence");
    failed.fail(
        "propose",
        "no transcript is stored in the project's analysis state",
    );
    failed.run_path = Some("runs/2.json".into());
    failed.run = Some(failed_run.record().clone());
    assert!(!failed.seal());
    save_certification(context.artifacts(), 2, &failed).expect("save failure report");
    let loaded = load_certification(context.artifacts(), 2).expect("load failure");
    assert_eq!(
        loaded.failure.as_ref().map(|fail| fail.step.as_str()),
        Some("propose")
    );
    assert!(
        loaded
            .failure
            .as_ref()
            .is_some_and(|fail| fail.message.contains("no transcript"))
    );

    let mut wrong_schema = report.clone();
    wrong_schema.schema = "other".into();
    assert!(wrong_schema.validate().is_err());
    let mut no_evidence = report.clone();
    no_evidence.evidence.clear();
    assert!(no_evidence.validate().is_err());
    let mut unexplained = report.clone();
    unexplained.certified = false;
    unexplained.failure = Some(CertificationFailure {
        step: "review".into(),
        message: "not a recorded stage".into(),
    });
    assert!(unexplained.validate().is_err());
    let mut incomplete = report.clone();
    incomplete.run = None;
    assert!(incomplete.validate().is_err());

    let mut reordered = report.clone();
    reordered.steps.swap(1, 2);
    assert!(reordered.validate().is_err(), "proposal steps are ordered");
    let mut unknown = report.clone();
    unknown.steps[1].name = "bogus".into();
    assert!(unknown.validate().is_err(), "unknown stages are refused");
    let mut after_failure = failed.clone();
    after_failure.steps.push(CertificationStep {
        name: "review".into(),
        ok: true,
        detail: "late stage".into(),
    });
    assert!(after_failure.validate().is_err(), "failure must be final");

    let mut wrong_revision = report.clone();
    wrong_revision.final_revision = 99;
    assert!(
        wrong_revision.validate().is_err(),
        "run revisions must agree"
    );
    let mut wrong_status = report.clone();
    wrong_status.run.as_mut().expect("run").status = RunStatus::Failed;
    assert!(wrong_status.validate().is_err(), "certified run is applied");
    let mut wrong_evidence = report.clone();
    wrong_evidence.evidence[0].provenance.intent = 99;
    assert!(wrong_evidence.validate().is_err(), "evidence must agree");
    assert!(
        save_certification(context.artifacts(), 9, &report).is_err(),
        "the saved run id must name the report's run"
    );
}

fn sample_evidence() -> EvidenceBundle {
    EvidenceBundle {
        provenance: EvidenceProvenance {
            intent: 1,
            expert: "clip".into(),
            expert_version: "0.1.0".into(),
            actor: Actor::Agent("clip/0.1.0".into()),
            base_revision: 7,
            created: 1,
        },
        diff: EvidenceDiff {
            sequences: Vec::new(),
            playhead: PlayheadEvidence {
                sequence_before: 1,
                sequence_after: 1,
                before: Seconds::from_integer(0),
                anchor: None,
                explicit: None,
                after: Seconds::from_integer(0),
                moved: false,
            },
        },
        expectations: Vec::new(),
        refs: EvidenceRefs::default(),
    }
}

#[test]
fn the_expert_api_has_no_approval_surface() {
    let context = include_str!("../src/context.rs");
    let intent = include_str!("../src/intent.rs");
    for needle in [
        "approve_intent",
        "skip_intent",
        "reject_intent",
        "IntentApprove",
        "IntentSkip",
        "IntentReject",
    ] {
        assert!(!context.contains(needle), "context.rs exposes {needle}");
        assert!(!intent.contains(needle), "intent.rs exposes {needle}");
    }
}

#[test]
fn a_run_records_the_prompt_outputs_and_direct_apply() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake).expect("context");
    let mut run = begin_run(&context, "make social clips", Some(1)).expect("begin run");
    assert_eq!(run.id(), 1);
    assert_eq!(run.record().status, RunStatus::Running);
    assert_eq!(run.record().base_revision, 7);

    let applied =
        apply_built(&mut context, |ctx| Ok(ctx.draft(1, "first clip"))).expect("apply directly");
    assert_eq!(applied.intent.state, IntentState::Applied);
    assert_eq!(applied.outcome.revision, 8);
    run.add_output(RunOutput {
        label: "clip_01:9x16".into(),
        intent: applied.intent.id,
        sequence: Some(2),
        state: applied.intent.state,
        data: json!({"aspect": "9x16"}),
    });
    run.finish(RunStatus::Applied, context.revision())
        .expect("finish run");
    let bytes = context.artifacts().read("runs/1.json").expect("read run");
    let record: RunRecord = serde_json::from_slice(&bytes).expect("parse run");
    assert_eq!(record.schema, nle_expert_kit::RUN_SCHEMA);
    assert_eq!(record.prompt, "make social clips");
    assert_eq!(record.source_sequence, Some(1));
    assert_eq!(record.status, RunStatus::Applied);
    assert_eq!(record.base_revision, 7);
    assert_eq!(record.final_revision, 8);
    assert_eq!(record.outputs.len(), 1);
    assert_eq!(record.outputs[0].sequence, Some(2));
}

#[test]
fn run_ids_never_recycle_and_parallel_starts_reserve_distinct_ids() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake).expect("context");
    let one = begin_run(&context, "first", None).expect("first run");
    let two = begin_run(&context, "second", None).expect("second run");
    assert_eq!((one.id(), two.id()), (1, 2));
    std::fs::remove_file(context.workspace().join(two.path())).expect("delete newest run");
    let three = begin_run(&context, "third", None).expect("third run");
    assert_eq!(
        three.id(),
        3,
        "deleting the newest run does not recycle its id"
    );
    drop(context);

    let root = dir.path().to_path_buf();
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let handles: Vec<_> = (0..2)
        .map(|_| {
            let root = root.clone();
            let barrier = barrier.clone();
            std::thread::spawn(move || {
                let fake = FakeNile::new(7);
                let context =
                    ExpertContext::from_handler(manifest(&["intent.*"]), &root, fake).expect("ctx");
                barrier.wait();
                let run = begin_run(&context, "parallel", None).expect("parallel run");
                run.id()
            })
        })
        .collect();
    let mut ids: Vec<u64> = handles
        .into_iter()
        .map(|handle| handle.join().expect("thread"))
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![4, 5], "concurrent starts reserve unique ids");
    for id in ids {
        let bytes = std::fs::read(
            dir.path()
                .join("experts/clip/runs")
                .join(format!("{id}.json")),
        )
        .expect("run record");
        let record: RunRecord = serde_json::from_slice(&bytes).expect("parse run");
        assert_eq!(record.id, id);
    }
    assert_eq!(
        std::fs::read_to_string(dir.path().join("experts/clip/runs/.next-id")).unwrap(),
        "6"
    );
}

#[cfg(unix)]
#[test]
fn begin_run_refuses_a_symlinked_runs_dir() {
    let dir = TempDir::new();
    let outside = TempDir::new();
    let fake = FakeNile::new(7);
    let context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake).expect("context");
    std::os::unix::fs::symlink(outside.path(), context.workspace().join("runs"))
        .expect("symlink runs");
    let error = begin_run(&context, "blocked", None).expect_err("symlinked runs must refuse");
    assert!(matches!(error, StoreError::Invalid(_)), "{error:?}");
    assert!(
        !outside.path().join(".lock").exists(),
        "the lock must not be created outside the workspace"
    );
}

#[test]
fn a_context_reads_perception_slices_and_the_catalog() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let mut context =
        ExpertContext::from_handler(manifest(&[]), dir.path(), fake).expect("context");

    let sheet = context
        .look_sheet(Some(1), vec![Seconds::from_integer(0)], false)
        .expect("sheet");
    assert_eq!(sheet.format, "ppm");
    assert_eq!(sheet.cells[0].frame, 0);

    let transcript = context
        .listen_transcript(
            1,
            None,
            Some(Seconds::from_integer(0)),
            Some(Seconds::from_integer(1)),
        )
        .expect("transcript slice");
    assert_eq!(transcript.asset, 1);
    assert_eq!(transcript.start, Seconds::from_integer(0));

    let levels = context
        .listen_levels(
            "a1-0000000000000000",
            Some(Seconds::from_integer(0)),
            Some(Seconds::from_integer(1)),
        )
        .expect("level slice");
    assert_eq!(levels.product, "a1-0000000000000000");

    let catalog = context.expectation_catalog().expect("catalog");
    assert!(
        catalog
            .entries
            .iter()
            .any(|entry| entry.name == "audio_levels")
    );
    let verdict = context
        .expectation_check(
            nle_core::expect::CatalogCheck::Duration {
                min: Some(Seconds::from_integer(0)),
                max: Some(Seconds::from_integer(10)),
            },
            Some(1),
        )
        .expect("check");
    assert_eq!(verdict.name, "duration");
    assert_eq!(verdict.result, nle_core::expect::CheckResult::Pass);
}

#[cfg(unix)]
#[test]
fn artifact_store_open_refuses_symlinked_root() {
    let dir = TempDir::new();
    let outside = TempDir::new();
    let link = dir.path().join("link");
    std::os::unix::fs::symlink(outside.path(), &link).expect("symlink root");
    let error = ArtifactStore::open(&link).expect_err("symlinked root must refuse");
    assert!(matches!(error, StoreError::Invalid(_)), "{error:?}");
    assert!(
        !outside.path().join("x.json").exists(),
        "nothing was created outside"
    );

    let nested = link.join("nested");
    let error = ArtifactStore::open(&nested).expect_err("symlinked ancestor must refuse");
    assert!(matches!(error, StoreError::Invalid(_)), "{error:?}");
    assert!(
        !outside.path().join("nested").exists(),
        "a symlinked ancestor must not create directories outside"
    );
}

#[cfg(unix)]
#[test]
fn artifact_store_opens_under_system_temp_dir() {
    let dir = TempDir::new();
    let real = dir.path().join("real");
    fs::create_dir(&real).expect("real dir");
    let system_link = dir.path().join("system-link");
    std::os::unix::fs::symlink(&real, &system_link).expect("symlink");
    let store = ArtifactStore::open(system_link.join("workspace"))
        .expect("a contained symlinked ancestor above the root is allowed");
    let artifact = store
        .put("frame", "artifacts/frame.ppm", b"ok")
        .expect("put");
    assert!(real.join("workspace/artifacts/frame.ppm").exists());
    assert!(store.verify(&artifact).expect("verify"));
}

#[test]
fn run_record_mut_cannot_change_identity() {
    let dir = TempDir::new();
    let fake = FakeNile::new(7);
    let context =
        ExpertContext::from_handler(manifest(&["intent.*"]), dir.path(), fake).expect("context");
    let mut run = begin_run(&context, "prompt", None).expect("begin");
    run.record_mut().prompt_mut().push_str(" edited");
    run.record_mut().outputs_mut().push(RunOutput {
        label: "x".into(),
        intent: 1,
        sequence: None,
        state: IntentState::Proposed,
        data: json!({}),
    });
    run.finish(RunStatus::Proposed, 7).unwrap();
    let record = run.record();
    assert_eq!(record.id, run.id(), "ledger identity matches its path");
    assert_eq!(record.expert, "clip");
    assert_eq!(record.prompt, "prompt edited");
    assert_eq!(record.outputs.len(), 1);
    let bytes = context.artifacts().read(run.path()).expect("read run");
    let stored: RunRecord = serde_json::from_slice(&bytes).expect("parse");
    assert_eq!(stored.id, run.id());
    assert_eq!(stored.schema, nle_expert_kit::RUN_SCHEMA);
}

#[test]
fn kit_docs_list_every_intent_draft_builder() {
    let source = include_str!("../src/intent.rs");
    let docs = include_str!("../../../docs/experts.md");
    let start = source.find("impl IntentDraft {").expect("IntentDraft impl");
    let end = start + source[start..].find("\n}").expect("impl end");
    let mut builders = Vec::new();
    let mut rest = &source[start..end];
    while let Some(at) = rest.find("pub fn ") {
        rest = &rest[at + "pub fn ".len()..];
        let name_end = rest.find('(').expect("builder name");
        let sig_end = rest.find('{').expect("builder body");
        if rest[..sig_end].contains("mut self") {
            builders.push(&rest[..name_end]);
        }
        rest = &rest[sig_end..];
    }
    for required in [
        "alternate",
        "brief",
        "scope",
        "sequence_plan",
        "payload",
        "action",
        "actions",
        "expectation",
        "expectations",
        "artifact",
        "artifacts",
        "base_revision",
    ] {
        assert!(
            builders.contains(&required),
            "builder scan missed {required}: {builders:?}"
        );
    }
    for builder in builders {
        assert!(
            docs.contains(&format!("`{builder}`")),
            "docs/experts.md omits IntentDraft::{builder}"
        );
    }
}

#[test]
fn expert_kit_docs_do_not_describe_an_approval_gate() {
    for (name, text) in [
        ("lib.rs", include_str!("../src/lib.rs")),
        ("fake.rs", include_str!("../src/fake.rs")),
        ("intent.rs", include_str!("../src/intent.rs")),
        ("store.rs", include_str!("../src/store.rs")),
        ("context.rs", include_str!("../src/context.rs")),
        ("run.rs", include_str!("../src/run.rs")),
    ] {
        for needle in [
            "human gate",
            "human-approval gate",
            "apply approved intents",
            "asking nile to render",
            "nile to render",
            "deliverable",
        ] {
            assert!(
                !text.to_ascii_lowercase().contains(needle),
                "{name} still describes an approval gate: {needle}"
            );
        }
    }
}
