//! Handler round trips: typed replies, preview-vs-apply revision rules and the
//! stale-anchor conflicts a real server rejects.

mod common;

use std::io::Cursor;
use std::path::PathBuf;

use common::{Fake, exchange, responses, summary};
use nle_core::jobs::{ExportPreset, JobExport};
use nle_core::{Action, AudioSettings, CanvasPreset, Fit, PresetChoice, ProjectDiff, Seconds};
use nle_protocol::{
    Call, Client, ClientError, Handler, INTERNAL_ERROR, Id, Outcome, PROTOCOL_VERSION, Preview,
    REVISION_CONFLICT, Reply, Response, RevisionConflict, RpcError, SequenceSettings,
    SequenceSummary,
};

#[test]
fn project_show_round_trips_through_the_typed_call() {
    let (reply, _) = exchange(&mut Fake::new(7), Call::ProjectShow);
    match reply.expect("show") {
        Reply::Project(project) => assert_eq!(project.revision, 7),
        other => panic!("expected project, got {other:?}"),
    }
}

#[test]
fn hello_advertises_the_protocol_and_methods() {
    let (reply, _) = exchange(&mut Fake::new(7), Call::Hello);
    let Reply::Hello(hello) = reply.expect("hello") else {
        panic!("expected hello");
    };
    assert_eq!(hello.protocol, PROTOCOL_VERSION);
    assert_eq!(
        hello.project_version,
        nle_core::project::PROJECT_VERSION,
        "hello reports the nile.json version this build reads"
    );
    assert_eq!(hello.revision, 7);
    assert_eq!(hello.depth, 0);
    assert_eq!(hello.active, 1);
    assert_eq!(
        hello.methods,
        nle_protocol::METHODS
            .iter()
            .map(|m| (*m).to_string())
            .collect::<Vec<_>>()
    );
}

#[test]
fn apply_moves_the_revision_and_preview_does_not() {
    let mut fake = Fake::new(7);
    let (preview, _) = exchange(
        &mut fake,
        Call::ActionPreview {
            base_revision: 7,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: None,
        },
    );
    assert_eq!(
        preview.expect("preview"),
        Reply::Preview(Preview {
            outcome: Outcome {
                revision: 7,
                depth: 0,
                desc: "preview 2".into(),
                changed: true,
                playhead: None,
                diff: Some(ProjectDiff::default()),
                ..Default::default()
            },
            evidence: None,
        })
    );

    let (applied, _) = exchange(
        &mut fake,
        Call::ActionApply {
            base_revision: 7,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: None,
        },
    );
    assert_eq!(
        applied.expect("apply"),
        Reply::Outcome(Outcome {
            revision: 8,
            depth: 0,
            desc: "applied 2".into(),
            changed: true,
            playhead: Some(Seconds::new(5, 2)),
            ..Default::default()
        })
    );
}

#[test]
fn the_anchor_is_an_input_and_the_playhead_is_the_result() {
    let mut fake = Fake::new(7);
    let (reply, _) = exchange(
        &mut fake,
        Call::ActionApply {
            base_revision: 7,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: Some(Seconds::new(3, 2)),
        },
    );
    assert_eq!(
        fake.last_from,
        Some(Seconds::new(3, 2)),
        "the handler sees the undo anchor"
    );
    match reply.expect("apply") {
        Reply::Outcome(outcome) => {
            assert_eq!(
                outcome.playhead,
                Some(Seconds::new(5, 2)),
                "the outcome is the edit's playhead, not the anchor"
            );
        }
        other => panic!("expected an outcome, got {other:?}"),
    }
}

#[test]
fn a_stale_base_revision_is_a_typed_conflict() {
    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::ActionApply {
            base_revision: 3,
            actions: vec![Action::Split { track: 0, at: 1.5 }],
            from: None,
        },
    );
    let error = reply.expect_err("stale base");
    let ClientError::Server(error) = error else {
        panic!("expected a server error, got {error:?}");
    };
    assert_eq!(error.code, REVISION_CONFLICT);
    assert_eq!(
        error.revision_conflict_data(),
        Some(RevisionConflict {
            expected: 3,
            actual: 7,
            intent: None,
        })
    );
}

#[test]
fn undo_and_redo_share_the_outcome_shape() {
    let mut fake = Fake::new(1);
    let (undone, _) = exchange(&mut fake, Call::Undo { base_revision: 1 });
    assert_eq!(
        undone.expect("undo"),
        Reply::Outcome(Outcome {
            revision: 0,
            depth: 0,
            desc: "undo".into(),
            changed: true,
            playhead: None,
            ..Default::default()
        })
    );
    let (redone, _) = exchange(&mut fake, Call::Redo { base_revision: 0 });
    assert_eq!(
        redone.expect("redo"),
        Reply::Outcome(Outcome {
            revision: 1,
            depth: 0,
            desc: "redo".into(),
            changed: true,
            playhead: None,
            ..Default::default()
        })
    );
}

#[test]
fn typed_sequence_helpers_match_their_calls() {
    let (_, output) = exchange(&mut Fake::new(7), Call::SequenceList);
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let list = client.sequences().expect("sequence list");
    assert_eq!(list.active, 1);
    assert_eq!(list.sequences.len(), 1);
    assert_eq!(list.sequences[0].audio, AudioSettings::default());

    let (_, output) = exchange(&mut Fake::new(7), Call::SequenceUse { id: 2 });
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let used = client.use_sequence(2).expect("sequence use");
    assert_eq!(used.active, 2);
    assert_eq!(used.sequence.id, 2);

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceAdd {
            base_revision: 7,
            name: "Vertical".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: None,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let added = client
        .add_sequence(7, "Vertical", Some(Seconds::from_integer(30)), None)
        .expect("sequence add");
    assert_eq!(added.revision, 8);
    assert_eq!(added.sequence.id, 2);

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceDerive {
            base_revision: 7,
            from: 1,
            name: "Vertical copy".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: None,
            preset: None,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let derived = client
        .derive_sequence(7, 1, "Vertical copy", None, None)
        .expect("sequence derive");
    assert_eq!(derived.revision, 8);
    assert_eq!(derived.sequence.id, 3);
    assert_eq!(derived.sequence.name, "Vertical copy");

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceRegenerate {
            base_revision: 7,
            id: 3,
            force: true,
            preset: None,
            inherit: false,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let regenerated = client
        .regenerate_sequence(7, 3, true)
        .expect("sequence regenerate");
    assert_eq!(regenerated.revision, 8);
    assert_eq!(regenerated.sequence.id, 3);
    assert_eq!(regenerated.sequence.name, "Regenerated (forced)");

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceRegenerate {
            base_revision: 7,
            id: 3,
            force: false,
            preset: Some(ExportPreset::Preview),
            inherit: false,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    client
        .regenerate_sequence_with_preset(
            7,
            3,
            false,
            Some(PresetChoice::Pin(ExportPreset::Preview)),
        )
        .expect("regenerate with a pin");

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceRegenerate {
            base_revision: 7,
            id: 3,
            force: false,
            preset: None,
            inherit: true,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    client
        .regenerate_sequence_with_preset(7, 3, false, Some(PresetChoice::Inherit))
        .expect("regenerate with inherit");

    let (_, output) = exchange(&mut Fake::new(7), Call::MediaList);
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let list = client.media_list().expect("media list");
    assert_eq!(list.assets[0].id, 1);

    let audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::from_integer(1),
    };
    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceAudio {
            base_revision: 7,
            audio,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let post = client.set_audio(7, audio).expect("sequence audio");
    assert_eq!(post.revision, 8);
    assert_eq!(post.sequence.audio, audio);
    assert_eq!(post.sequence.audio.fade_in, Seconds::new(1, 2));

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequencePreset {
            base_revision: 7,
            id: 2,
            preset: Some(ExportPreset::Max),
            inherit: false,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let preset = client
        .set_preset(7, 2, ExportPreset::Max)
        .expect("sequence preset");
    assert_eq!(preset.revision, 8);
    assert_eq!(preset.sequence.id, 2);
    assert_eq!(preset.sequence.preset, ExportPreset::Max);

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequencePreset {
            base_revision: 7,
            id: 2,
            preset: None,
            inherit: true,
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let inherited = client.inherit_preset(7, 2).expect("sequence inherit");
    assert_eq!(inherited.revision, 8);
    assert_eq!(inherited.sequence.id, 2);
    assert_eq!(
        inherited.sequence.preset,
        ExportPreset::Balanced,
        "the fake has no source, so inherit reports the model default"
    );

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::MediaAdd {
            base_revision: 7,
            paths: vec![PathBuf::from("/media/extra.mp4")],
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let added = client
        .add_media(7, vec![PathBuf::from("/media/extra.mp4")])
        .expect("media add");
    assert_eq!(added.revision, 8);
    assert_eq!(added.assets[0].id, 2);

    let summary = SequenceSummary {
        video: None,
        fps: None,
        ..summary(1, "Sequence 1")
    };
    let value = serde_json::to_value(summary).expect("summary");
    assert!(value.get("video").is_none(), "{value}");
    assert!(value.get("fps").is_none(), "{value}");
}

#[test]
fn a_stale_job_submit_is_a_revision_conflict() {
    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::JobSubmit {
            base_revision: 6,
            output: PathBuf::from("/media/out.mp4"),
            sequence: 1,
            export: JobExport::default(),
            batch: None,
        },
    );
    let error = reply.expect_err("stale");
    assert!(error.to_string().contains("revision"), "{error}");
}

#[test]
fn a_handler_with_the_wrong_reply_kind_is_an_internal_error() {
    struct Wrong;
    impl Handler for Wrong {
        fn handle(&mut self, _: &Call) -> Result<Reply, RpcError> {
            Ok(Reply::Edl("not a project".into()))
        }
    }
    let mut wrong = Wrong;
    let responses = responses(
        r#"{"jsonrpc":"2.0","id":5,"method":"project.show"}"#,
        &mut wrong,
    );
    match &responses[0] {
        Response::Error { id, error } => {
            assert_eq!(id, &Some(Id::from(5u64)));
            assert_eq!(error.code, INTERNAL_ERROR);
        }
        other => panic!("expected an internal error, got {other:?}"),
    }
}

#[test]
fn typed_canvas_helpers_send_the_preset() {
    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceAdd {
            base_revision: 7,
            name: "Vertical".into(),
            fps: None,
            video: None,
            canvas: Some(CanvasPreset::Portrait9x16),
            fit: None,
            preset: None,
        },
    );
    let mut sent = Vec::new();
    let mut client = Client::new(Cursor::new(output), &mut sent);
    let reply = client
        .add_sequence_with_canvas(7, "Vertical", None, CanvasPreset::Portrait9x16, None)
        .expect("add with canvas");
    assert_eq!(reply.sequence.id, 2);
    let request: serde_json::Value = serde_json::from_slice(&sent).expect("add request");
    assert_eq!(request["method"], "sequence.add");
    assert_eq!(request["params"]["canvas"], "9x16");
    assert!(
        request["params"].get("video").is_none(),
        "the helper sends a canvas, not a resolved video: {request}"
    );

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceDerive {
            base_revision: 7,
            from: 1,
            name: "Feed".into(),
            fps: None,
            video: None,
            canvas: Some(CanvasPreset::Portrait4x5),
            fit: None,
            preset: None,
        },
    );
    let mut sent = Vec::new();
    let mut client = Client::new(Cursor::new(output), &mut sent);
    let reply = client
        .derive_sequence_with_canvas(7, 1, "Feed", None, CanvasPreset::Portrait4x5, None)
        .expect("derive with canvas");
    assert_eq!(reply.sequence.id, 3);
    let request: serde_json::Value = serde_json::from_slice(&sent).expect("derive request");
    assert_eq!(request["method"], "sequence.derive");
    assert_eq!(request["params"]["canvas"], "4x5");
}

#[test]
fn typed_settings_helpers_send_fit() {
    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceAdd {
            base_revision: 7,
            name: "Vertical".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: Some(Fit::Contain),
            preset: None,
        },
    );
    let mut sent = Vec::new();
    let mut client = Client::new(Cursor::new(output), &mut sent);
    client
        .add_sequence_with_settings(
            7,
            "Vertical",
            SequenceSettings {
                fit: Some(Fit::Contain),
                ..Default::default()
            },
        )
        .expect("add with fit");
    let request: serde_json::Value = serde_json::from_slice(&sent).expect("request");
    assert_eq!(request["params"]["fit"], "contain");
    assert!(request["params"].get("canvas").is_none());

    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::SequenceDerive {
            base_revision: 7,
            from: 1,
            name: "Feed".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: Some(Fit::Cover),
            preset: None,
        },
    );
    let mut sent = Vec::new();
    let mut client = Client::new(Cursor::new(output), &mut sent);
    client
        .derive_sequence_with_settings(
            7,
            1,
            "Feed",
            SequenceSettings {
                fit: Some(Fit::Cover),
                ..Default::default()
            },
        )
        .expect("derive with fit");
    let request: serde_json::Value = serde_json::from_slice(&sent).expect("request");
    assert_eq!(request["params"]["fit"], "cover");
}

#[test]
fn an_intent_conflict_names_the_stale_intent() {
    let error = RpcError::revision_conflict_for(4, 3, 7);
    assert_eq!(error.code, REVISION_CONFLICT);
    assert_eq!(error.message, "intent 4: revision conflict");
    assert_eq!(
        error.revision_conflict_data(),
        Some(RevisionConflict {
            expected: 3,
            actual: 7,
            intent: Some(4),
        })
    );
}
