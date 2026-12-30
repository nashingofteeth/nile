//! The expert's safety contracts: direct apply, stale CAS, no approval gate,
//! and no render ownership.

mod common;

use std::fs;
use std::path::Path;

use nle_core::IntentState;
use nle_expert_kit::{ContextError, ExpertContext, FakeNile};
use nle_protocol::{ClientError, INVALID_PARAMS, REVISION_CONFLICT, RevisionConflict, RpcError};
use serde_json::json;

#[test]
fn a_proposed_intent_applies_directly_without_human_approval() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let fake = FakeNile::new(3);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), fake)
        .expect("an in-process context");
    let draft = context.draft(1, "apply directly");
    let intent = context.propose(draft).expect("propose");
    assert_eq!(intent.state, IntentState::Proposed);
    assert!(!intent.approval.required, "post-review runs need no gate");

    let applied = context.apply_intent(intent.id).expect("direct apply");
    assert_eq!(applied.intent.state, IntentState::Applied);
    assert_eq!(applied.outcome.revision, 4);
}

#[test]
fn a_propose_only_caller_can_stop_before_apply() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let fake = FakeNile::new(7);
    let mut context = ExpertContext::from_handler(common::manifest(), dir.path(), fake.clone())
        .expect("an in-process context");
    let draft = context
        .draft(1, "propose only")
        .payload(json!({"candidate": "fixture"}));
    let intent = context.propose(draft).expect("propose");
    assert_eq!(intent.state, IntentState::Proposed);
    assert_eq!(fake.revision(), 7, "proposing did not apply");
    assert_eq!(
        fake.stored(intent.id).expect("stored").state,
        IntentState::Proposed
    );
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
    assert_eq!(fake.bump(), 8, "another writer moved the project");

    let error = context.apply_intent(intent.id).expect_err("stale apply");
    let conflict: RevisionConflict = match error {
        ContextError::Client(ClientError::Server(RpcError { code, data, .. })) => {
            assert_eq!(code, REVISION_CONFLICT);
            serde_json::from_value(data.expect("conflict data")).expect("conflict shape")
        }
        other => panic!("expected a revision conflict, got {other:?}"),
    };
    assert_eq!(conflict.expected, 7);
    assert_eq!(conflict.actual, 8);

    assert_eq!(context.refresh().expect("refresh").revision, 8);
    let stale_intent = context.apply_intent(intent.id).expect_err("stale baseline");
    match stale_intent {
        ContextError::Client(ClientError::Server(RpcError { code, data, .. })) => {
            assert_eq!(code, REVISION_CONFLICT);
            let conflict: RevisionConflict =
                serde_json::from_value(data.expect("conflict data")).expect("conflict shape");
            assert_eq!(conflict.intent, Some(intent.id));
        }
        other => panic!("expected an intent conflict, got {other:?}"),
    }
    let fresh = context
        .propose(context.draft(1, "fresh proposal"))
        .expect("fresh");
    assert_eq!(fresh.base_revision, 8);
    let applied = context.apply_intent(fresh.id).expect("fresh apply");
    assert_eq!(applied.outcome.revision, 9);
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

fn collect_rust_sources(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
    for entry in fs::read_dir(dir).expect("src dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rust_sources(&path, out);
        } else if path.extension().and_then(|ext| ext.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

#[test]
fn comments_do_not_name_removed_deliver_or_approval_gate() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    collect_rust_sources(&src, &mut files);
    let mut comments = 0;
    for path in &files {
        let text = fs::read_to_string(path).expect("read source");
        for (index, line) in text.lines().enumerate() {
            let Some(comment) = line.find("//").map(|at| &line[at..]) else {
                continue;
            };
            comments += 1;
            let lower = comment.to_ascii_lowercase();
            for needle in [
                "`deliver`",
                "human approval",
                "approved intent",
                "requires approval",
                "needs approval",
                "for approval",
                "awaiting approval",
                "approval happens",
                "pre-approved",
            ] {
                assert!(
                    !lower.contains(needle),
                    "{}:{} names stale approval/deliver flow: {needle}",
                    path.display(),
                    index + 1
                );
            }
        }
    }
    assert!(files.len() >= 6 && comments > 0, "scanned clip comments");

    for (name, text) in [
        (
            "docs/experts/clip.md",
            include_str!("../../../docs/experts/clip.md"),
        ),
        ("skill/SKILL.md", include_str!("../skill/SKILL.md")),
    ] {
        let lower = text.to_ascii_lowercase();
        for needle in [
            "pre-approved",
            "human approval",
            "approved intent",
            "requires approval",
            "needs approval",
            "for approval",
            "awaiting approval",
            "approval happens",
        ] {
            assert!(
                !lower.contains(needle),
                "{name} names stale approval flow: {needle}"
            );
        }
    }
}

#[test]
fn the_manifest_is_valid_and_requires_the_run_methods() {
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
    assert!(
        manifest
            .protocol
            .requires
            .iter()
            .any(|method| method == "sequence.*"),
        "run switches back to the source sequence between applied clips"
    );
    assert!(
        !manifest.protocol.requires.iter().any(|m| m == "job.*"),
        "the expert never submits render jobs"
    );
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
fn a_bad_manifest_capability_is_still_refused() {
    let dir = tempfile::tempdir().expect("a temp workspace");
    let mut manifest = common::manifest();
    manifest.protocol.requires.push("not.real.*".into());
    let error = ExpertContext::from_handler(manifest, dir.path(), FakeNile::new(1))
        .expect_err("missing capability");
    assert!(matches!(error, ContextError::Capability(_)), "{error:?}");
}

#[test]
fn invalid_manifest_fields_are_not_silently_ignored() {
    let mut manifest = common::manifest();
    manifest.permissions.project = "root".into();
    assert!(manifest.validate().is_err());
    let _ = INVALID_PARAMS;
}
