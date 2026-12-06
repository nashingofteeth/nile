//! The expert's safety contracts: the human gate, stale CAS, and no approvals.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clip_expert::{Error, apply_approved, deliver, wait_for_job};
use nle_core::jobs::{JOB_VERSION, JobProgress, JobRecord, JobState};
use nle_core::{Actor, Intent, IntentSequence, IntentState, Project, Seconds};
use nle_expert_kit::{ContextError, ExpertContext, FakeNile};
use nle_protocol::{
    Call, ClientError, Handler, Hello, INVALID_PARAMS, REVISION_CONFLICT, Reply, RevisionConflict,
    RpcError,
};
use serde_json::json;

#[test]
fn applying_before_the_human_gate_is_refused() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let fake = FakeNile::new(3);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), fake)
        .expect("an in-process context");
    let draft = context.draft(1, "needs approval");
    let intent = context.propose(draft).expect("propose");

    let error = apply_approved(&mut context, intent.id).expect_err("unapproved apply");
    match error {
        Error::Context(ContextError::Client(ClientError::Server(RpcError { code, .. }))) => {
            assert_eq!(code, INVALID_PARAMS);
        }
        other => panic!("expected the server's approval refusal, got {other:?}"),
    }
}

#[test]
fn a_stale_revision_refuses_apply_until_the_expert_refreshes() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let fake = FakeNile::new(7);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), fake.clone())
        .expect("an in-process context");
    let draft = context
        .draft(1, "stale proposal")
        .payload(json!({"candidate": "fixture"}));
    let intent = context.propose(draft).expect("propose");
    fake.approve(intent.id).expect("the human gate");
    assert_eq!(fake.bump(), 8, "another writer moved the project");

    let error = apply_approved(&mut context, intent.id).expect_err("stale apply");
    match error {
        Error::Context(ContextError::Client(ClientError::Server(RpcError {
            code,
            data,
            message,
        }))) => {
            assert_eq!(code, REVISION_CONFLICT, "{message}");
            let conflict: RevisionConflict =
                serde_json::from_value(data.expect("conflict data")).expect("conflict shape");
            assert_eq!(conflict.expected, 7);
            assert_eq!(conflict.actual, 8);
        }
        other => panic!("expected a revision conflict, got {other:?}"),
    }

    // Recovery is a fresh proposal at the refreshed revision, never a guessed
    // token.
    assert_eq!(context.refresh().expect("refresh").revision, 8);
    let draft = context.draft(1, "fresh proposal");
    let fresh = context.propose(draft).expect("fresh proposal");
    assert_eq!(fresh.base_revision, 8);
}

#[test]
fn the_expert_crate_exposes_no_approval_surface() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    for entry in fs::read_dir(&src).expect("src dir").flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read source");
        for needle in [
            "approve_intent",
            "skip_intent",
            "reject_intent",
            "IntentApprove",
            "IntentSkip",
            "IntentReject",
            "fn approve",
            "fn skip",
            "fn reject",
        ] {
            assert!(
                !text.contains(needle),
                "{} exposes {needle}",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(checked >= 6, "scanned every module ({checked})");
}

#[test]
fn the_manifest_is_valid_and_requires_the_slice_methods() {
    let manifest = common::manifest();
    assert_eq!(manifest.name, "clip");
    assert_eq!(manifest.entrypoints.cli, "clipgen");
    assert_eq!(manifest.permissions.state.as_deref(), Some("experts/clip"));
    assert!(
        manifest
            .protocol
            .requires
            .iter()
            .any(|method| method == "intent.*")
    );
    assert!(manifest.permissions.render);
    assert!(
        manifest
            .permissions
            .network
            .iter()
            .any(|provider| provider == "opencode"),
        "the miner/judge call opencode"
    );
    assert!(
        manifest.models.get("miner").is_some(),
        "the manifest declares its model roles"
    );
}

#[test]
fn an_existing_deliverable_refuses_before_the_intent_applies() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let fake = FakeNile::new(3);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), fake.clone())
        .expect("an in-process context");
    let draft = context
        .draft(1, "existing output")
        .payload(json!({"candidate": "fixture"}));
    let intent = context.propose(draft).expect("propose");
    fake.approve(intent.id).expect("the human gate");

    let output = context
        .workspace()
        .join("deliverables")
        .join(format!("intent-{}.mp4", intent.id));
    fs::create_dir_all(output.parent().expect("a parent")).expect("deliverables dir");
    fs::write(&output, b"an earlier render").expect("pre-existing deliverable");

    let error = deliver(&mut context, intent.id, None, Duration::from_secs(1))
        .expect_err("an existing deliverable must be refused");
    assert!(
        matches!(&error, Error::OutputExists(path) if path == &output),
        "{error:?}"
    );
    assert_eq!(
        fake.stored(intent.id).expect("the stored intent").state,
        IntentState::Approved,
        "the refusal happened before apply left the intent applied"
    );
}

/// A server whose project has two sequences: the active one and a separate
/// derive source. `deliver` must preflight the intent's source, not the active
/// sequence the session happens to show.
struct TwoSequences {
    project: Project,
    intent: Intent,
}

impl TwoSequences {
    fn new(active_fps: Option<Seconds>, source_fps: Option<Seconds>) -> Self {
        let mut project = Project::new();
        project.active_sequence_mut().fps = active_fps;
        let source = project
            .add_sequence("source", source_fps, None)
            .expect("the source sequence");
        let mut intent = Intent::proposed(
            "clip".into(),
            "0.1.0".into(),
            Actor::Agent("clip/0.1.0".into()),
            source,
            "clip source".into(),
            0,
            true,
        );
        intent.id = 1;
        intent.sequence_plan = Some(IntentSequence::Derive {
            from: source,
            name: "clip".into(),
            video: None,
            canvas: None,
            fit: None,
            fps: None,
            preset: None,
            audio_source: None,
            force: false,
        });
        Self { project, intent }
    }
}

impl Handler for TwoSequences {
    fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
        match call {
            Call::Hello => Ok(Reply::Hello(Hello::new(0, 0, 1))),
            Call::IntentGet { id } if *id == self.intent.id => {
                Ok(Reply::Intent(self.intent.clone()))
            }
            Call::ProjectShow => Ok(Reply::Project(self.project.clone())),
            // Reaching apply proves the preflight let this intent through.
            Call::IntentApply { .. } => Err(RpcError::invalid_params("reached apply")),
            other => Err(RpcError::method_not_found(other.method())),
        }
    }
}

#[test]
fn deliver_refuses_a_rate_less_source_even_when_the_active_sequence_has_a_rate() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let handler = TwoSequences::new(Some(Seconds::from_integer(30)), None);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), handler)
        .expect("an in-process context");

    let error = deliver(&mut context, 1, None, Duration::from_secs(1))
        .expect_err("the intent's rate-less source must be refused");
    assert!(
        matches!(error, Error::NoBaseRate),
        "the refusal happens before apply: {error:?}"
    );
}

#[test]
fn deliver_allows_a_rate_having_source_when_the_active_sequence_has_no_rate() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let handler = TwoSequences::new(None, Some(Seconds::from_integer(30)));
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), handler)
        .expect("an in-process context");

    let error = deliver(&mut context, 1, None, Duration::from_secs(1))
        .expect_err("the fake applies no edit");
    assert!(
        !matches!(error, Error::NoBaseRate),
        "the active sequence's rate is irrelevant to this intent: {error:?}"
    );
    assert!(
        error.to_string().contains("reached apply"),
        "the intent cleared preflight and reached apply: {error}"
    );
}

#[test]
fn a_job_that_never_finishes_times_out() {
    /// A server that reports one permanently running job.
    struct StuckJob;

    impl Handler for StuckJob {
        fn handle(&mut self, call: &Call) -> Result<Reply, RpcError> {
            match call {
                Call::Hello => Ok(Reply::Hello(Hello::new(0, 0, 1))),
                Call::JobGet { id } => Ok(Reply::Job(JobRecord {
                    version: JOB_VERSION,
                    id: *id,
                    state: JobState::Running,
                    revision: 0,
                    sequence: 1,
                    output: PathBuf::from("/dev/null"),
                    export: Default::default(),
                    created_at: 0,
                    started_at: None,
                    finished_at: None,
                    progress: JobProgress::default(),
                    report: None,
                    error: None,
                    snapshot: PathBuf::from("/dev/null"),
                })),
                other => Err(RpcError::method_not_found(other.method())),
            }
        }
    }

    let dir = tempfile::tempdir().expect("a temp workspace");
    let mut context =
        ExpertContext::from_handler(common::manifest(), dir.path(), StuckJob).expect("a context");
    let error = wait_for_job(&mut context, 7, Duration::from_millis(1))
        .expect_err("a running job must time out");
    assert!(
        matches!(error, Error::JobTimeout { id: 7, .. }),
        "{error:?}"
    );
}
