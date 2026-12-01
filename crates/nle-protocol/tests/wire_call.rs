//! Golden typed-call forms: each `Call` encodes to its documented JSON and
//! decodes back, including jobs, annotations and transcripts.

mod common;

use std::io::Cursor;
use std::path::PathBuf;

use common::{Fake, all_calls, exchange, responses, sample_intent, summary};
use nle_core::analysis::Word;
use nle_core::jobs::{ExportPreset, JobExport, JobState};
use nle_core::{
    Action, Actor, AudioSettings, CanvasPreset, Fit, IntentScope, IntentSequence, Seconds,
    VideoSettings,
};
use nle_protocol::{
    Call, Client, Event, INVALID_PARAMS, Id, JobPruneFailure, JobPruneReply, METHOD_NOT_FOUND,
    Reply, Request, Response, SequenceOriginSummary, SequenceSummary,
};
use serde_json::{Value, json};

#[test]
fn golden_action_apply_request() {
    let call = Call::ActionApply {
        base_revision: 7,
        actions: vec![Action::Split { track: 0, at: 1.5 }],
        from: None,
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"action.apply","params":{"actions":[{"action":"split","at":1.5,"track":0}],"base_revision":7}}"#
    );
}

#[test]
fn the_anchor_is_rational_on_the_wire() {
    let call = Call::ActionApply {
        base_revision: 7,
        actions: vec![Action::Split { track: 0, at: 1.5 }],
        from: Some(Seconds::new(3, 2)),
    };
    let params = call.params().expect("params");
    assert_eq!(params["from"], "3/2");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);
}

#[test]
fn golden_sequence_calls_and_events() {
    let call = Call::SequenceAdd {
        base_revision: 7,
        name: "Vertical".into(),
        fps: Some(Seconds::from_integer(30)),
        video: None,
        canvas: None,
        fit: None,
        preset: None,
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"sequence.add","params":{"base_revision":7,"fps":"30/1","name":"Vertical"}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceDerive {
        base_revision: 7,
        from: 1,
        name: "Vertical copy".into(),
        fps: Some(Seconds::new(30_000, 1001)),
        video: Some(VideoSettings {
            width: 1080,
            height: 1920,
        }),
        canvas: None,
        fit: None,
        preset: None,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.derive","params":{"base_revision":7,"fps":"30000/1001","from":1,"name":"Vertical copy","video":{"height":1920,"width":1080}}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceRegenerate {
        base_revision: 7,
        id: 3,
        force: true,
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.regenerate","params":{"base_revision":7,"force":true,"id":3}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequenceAudio {
        base_revision: 7,
        audio: AudioSettings {
            normalize: true,
            fade_in: Seconds::new(1, 2),
            fade_out: Seconds::from_integer(1),
        },
    };
    let request = Request::new(
        Id::from(2u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":2,"method":"sequence.audio","params":{"audio":{"fade_in":"1/2","fade_out":"1/1","normalize":true},"base_revision":7}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    let call = Call::SequencePreset {
        base_revision: 7,
        id: 2,
        preset: ExportPreset::Max,
    };
    let request = Request::new(
        Id::from(3u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":3,"method":"sequence.preset","params":{"base_revision":7,"id":2,"preset":"max"}}"#
    );
    assert_eq!(
        Call::decode(call.method(), call.params().expect("params")).expect("decode"),
        call
    );

    // An omitted preset is the model default (balanced), not a new field in
    // the golden form: additive wire fields stay off the wire when unset.
    let with_preset = Call::SequenceAdd {
        base_revision: 7,
        name: "Master".into(),
        fps: None,
        video: None,
        canvas: None,
        fit: None,
        preset: Some(ExportPreset::Max),
    };
    let params = with_preset.params().expect("params");
    assert_eq!(params["preset"], "max");
    assert_eq!(
        Call::decode(
            "sequence.add",
            json!({"base_revision": 7, "name": "Master"})
        )
        .expect("omitted preset"),
        Call::SequenceAdd {
            base_revision: 7,
            name: "Master".into(),
            fps: None,
            video: None,
            canvas: None,
            fit: None,
            preset: None,
        }
    );

    let event = Event::SequenceChanged {
        active: 2,
        revision: 4,
    };
    assert_eq!(
        serde_json::to_string(&event.notification().expect("notification")).expect("serialize"),
        r#"{"jsonrpc":"2.0","method":"sequence.changed","params":{"active":2,"revision":4}}"#
    );
}

/// A summary names only where a sequence came from, never the derive spec:
/// the spec is model state a client reads from `project.show`.
#[test]
fn a_sequence_summary_reports_origin_and_manual_edits() {
    let derived = SequenceSummary {
        origin: SequenceOriginSummary::Derived { from: 1 },
        manual_edits: 2,
        ..summary(3, "Vertical")
    };
    let value = serde_json::to_value(&derived).expect("summary");
    assert_eq!(value["origin"], json!({"kind": "derived", "from": 1}));
    assert_eq!(value["manual_edits"], 2);
    assert!(
        value["origin"].get("spec").is_none(),
        "the derive spec stays out of the summary: {value}"
    );
    assert_eq!(
        serde_json::from_value::<SequenceSummary>(value).expect("round trip"),
        derived
    );

    let root = summary(1, "Sequence 1");
    let value = serde_json::to_value(&root).expect("summary");
    assert_eq!(value["origin"], json!({"kind": "root"}));
    assert_eq!(value["manual_edits"], 0);
}

/// Summaries written before these fields existed still parse: missing reads
/// as root with no manual edits, not as a decode error.
#[test]
fn a_summary_from_before_origin_parses_as_root() {
    let old = json!({
        "id": 1,
        "name": "Sequence 1",
        "fps": "30/1",
        "audio": {"normalize": false, "fade_in": "0/1", "fade_out": "0/1"},
        "preset": "balanced",
        "playhead": "3/2",
        "clips": 2
    });
    let parsed: SequenceSummary = serde_json::from_value(old).expect("old summary");
    assert_eq!(parsed.origin, SequenceOriginSummary::Root);
    assert_eq!(parsed.manual_edits, 0);
}

/// A newer peer's origin kind must not fail the whole summary: an unknown tag
/// decodes as `Unknown`, leaving the rest readable.
#[test]
fn a_summary_tolerates_an_unknown_origin_kind() {
    let future = json!({
        "id": 4,
        "name": "Imported",
        "playhead": "0/1",
        "clips": 0,
        "origin": {"kind": "imported", "asset": 9}
    });
    let parsed: SequenceSummary = serde_json::from_value(future).expect("future summary");
    assert_eq!(parsed.origin, SequenceOriginSummary::Unknown);
    assert_eq!(parsed.manual_edits, 0);
}

#[test]
fn golden_media_add_request() {
    let call = Call::MediaAdd {
        base_revision: 7,
        paths: vec![PathBuf::from("/media/red.mp4")],
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"media.add","params":{"base_revision":7,"paths":["/media/red.mp4"]}}"#
    );
}

#[test]
fn golden_job_submit_request_and_round_trip() {
    let call = Call::JobSubmit {
        base_revision: 7,
        output: PathBuf::from("/media/out.mp4"),
        sequence: 2,
        export: JobExport {
            preset: ExportPreset::Max,
            crf: Some(20),
            encoder_preset: None,
        },
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"job.submit","params":{"base_revision":7,"export":{"crf":20,"preset":"max"},"output":"/media/out.mp4","sequence":2}}"#
    );

    let (reply, _) = exchange(&mut Fake::new(7), call.clone());
    let Reply::Job(job) = reply.expect("submit") else {
        panic!("expected a job");
    };
    assert_eq!(job.state, JobState::Queued);
    assert_eq!(job.sequence, 2);
    assert_eq!(job.output, PathBuf::from("/media/out.mp4"));

    let (reply, _) = exchange(&mut Fake::new(7), Call::JobList);
    let Reply::Jobs(list) = reply.expect("list") else {
        panic!("expected jobs");
    };
    assert_eq!(list.jobs.len(), 1);

    // Cancel is a job reply plus its terminal event, in that order.
    let (reply, output) = exchange(&mut Fake::new(7), Call::JobCancel { id: 4 });
    assert!(matches!(reply, Ok(Reply::Job(ref job)) if job.state == JobState::Cancelled));
    let lines: Vec<&str> = std::str::from_utf8(&output)
        .expect("utf-8")
        .lines()
        .collect();
    assert_eq!(lines.len(), 2, "one response plus one event: {lines:?}");
    let event: Value = serde_json::from_str(lines[1]).expect("event envelope");
    assert_eq!(
        event,
        json!({
            "jsonrpc": "2.0",
            "method": "job.changed",
            "params": {"id": 4, "state": "cancelled"}
        })
    );
    // Retention: removing a terminal job is an id-only call returning the
    // removed record, not a unit reply.
    let remove = Call::JobRemove { id: 5 };
    let request = Request::new(
        Id::from(1u64),
        remove.method(),
        remove.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"job.remove","params":{"id":5}}"#
    );
    let (reply, _) = exchange(&mut Fake::new(7), remove);
    assert!(matches!(reply, Ok(Reply::Job(ref job)) if job.id == 5));
}

#[test]
fn golden_job_prune_request_and_typed_helper() {
    let call = Call::JobPrune {
        keep: 2,
        older_than_days: Some(7),
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"job.prune","params":{"keep":2,"older_than_days":7}}"#
    );

    // The window is optional: omitting it asks for a pure count prune.
    let call = Call::JobPrune {
        keep: 0,
        older_than_days: None,
    };
    let request = Request::new(
        Id::from(1u64),
        call.method(),
        call.params().expect("params"),
    );
    assert_eq!(
        serde_json::to_string(&request).expect("serialize"),
        r#"{"jsonrpc":"2.0","id":1,"method":"job.prune","params":{"keep":0}}"#
    );

    // The typed helper decodes the removed ids.
    let (_, output) = exchange(
        &mut Fake::new(7),
        Call::JobPrune {
            keep: 3,
            older_than_days: Some(1),
        },
    );
    let mut client = Client::new(Cursor::new(output), Vec::new());
    let pruned = client.prune_jobs(3, Some(1)).expect("job prune");
    assert_eq!(pruned.removed, vec![3, 4]);
    assert!(pruned.failed.is_empty());

    // A partial pass keeps its removed ids and names the failure; an empty
    // failure list is omitted from the wire form.
    let reply = JobPruneReply {
        removed: vec![1, 2],
        failed: vec![JobPruneFailure {
            id: 3,
            error: "permission denied".into(),
        }],
    };
    let value = serde_json::to_value(&reply).expect("serialize reply");
    assert_eq!(
        value,
        json!({
            "removed": [1, 2],
            "failed": [{"id": 3, "error": "permission denied"}]
        })
    );
    let decoded: JobPruneReply = serde_json::from_value(value).expect("decode reply");
    assert_eq!(decoded, reply);
    assert_eq!(
        serde_json::to_value(JobPruneReply {
            removed: vec![1],
            failed: Vec::new(),
        })
        .expect("serialize clean reply"),
        json!({"removed": [1]})
    );
}

#[test]
fn unit_calls_and_unknown_fields_are_validated() {
    assert_eq!(
        Call::decode("project.show", json!({})).expect("empty params"),
        Call::ProjectShow
    );
    assert_eq!(
        Call::decode("hello", Value::Null).expect("null params"),
        Call::Hello
    );
    assert_eq!(
        Call::decode("timeline.edl", Value::Null).expect("omitted params"),
        Call::TimelineEdl { track: None },
        "every field is optional, so omitted params is an empty object"
    );
    assert_eq!(
        Call::decode("timeline.edl", json!({})).expect("empty params"),
        Call::TimelineEdl { track: None }
    );
    assert_eq!(
        Call::decode("maybe", json!({}))
            .expect_err("unknown method")
            .code,
        METHOD_NOT_FOUND
    );
    assert_eq!(
        Call::decode("timeline.edl", json!({"trak": 0}))
            .expect_err("a typo is not silently ignored")
            .code,
        INVALID_PARAMS
    );
    assert_eq!(
        Call::decode("action.apply", json!({}))
            .expect_err("missing fields")
            .code,
        INVALID_PARAMS
    );
}

#[test]
fn a_call_without_params_uses_an_empty_object() {
    let mut fake = Fake::new(0);
    let responses = responses(
        r#"{"jsonrpc":"2.0","id":7,"method":"timeline.edl"}"#,
        &mut fake,
    );
    match &responses[0] {
        Response::Result { id, result } => {
            assert_eq!(id, &Id::from(7u64));
            assert_eq!(result.as_str(), Some("TITLE: fake None"));
        }
        other => panic!("expected an EDL, got {other:?}"),
    }
}

#[test]
fn annotation_check_round_trips_with_and_without_ids() {
    let bare = Call::AnnotationCheck {
        report: PathBuf::from("/media/out.mp4"),
        sequence: None,
        id: Vec::new(),
    };
    let params = bare.params().expect("params");
    assert_eq!(params["report"], "/media/out.mp4");
    assert_eq!(
        Call::decode("annotation.check", params).expect("decode"),
        bare
    );
    // Both filters are optional, so a hand-written request may omit them and
    // still land on the same typed call.
    assert_eq!(
        Call::decode("annotation.check", json!({"report": "/media/out.mp4"}))
            .expect("omitted filters"),
        bare
    );

    let call = Call::AnnotationCheck {
        report: PathBuf::from("/media/out.mp4"),
        sequence: Some(1),
        id: vec![3, 4],
    };
    let (reply, output) = exchange(&mut Fake::new(7), call);
    let Reply::Checks(checks) = reply.expect("checks") else {
        panic!("expected a check report");
    };
    assert_eq!(checks.report().sequence, 1);
    assert_eq!(checks.report().frame_count, 60);
    assert_eq!(checks.checks().len(), 2);
    assert_eq!(checks.summary().pass, 2);

    let output = String::from_utf8(output).expect("utf-8");
    let response: Value =
        serde_json::from_str(output.lines().next().expect("one response")).expect("json");
    assert_eq!(
        response["result"]["report"],
        json!({
            "output": "/media/out.mp4",
            "sequence": 1,
            "revision": 7,
            "frame_count": 60
        })
    );
    assert_eq!(
        response["result"]["checks"][0],
        json!({
            "id": 3,
            "check": "cam",
            "status": "open",
            "result": "pass",
            "frames": [0, 60]
        })
    );
    assert_eq!(
        response["result"]["summary"],
        json!({"pass": 2, "fail": 0, "unverifiable": 0})
    );
}

#[test]
fn the_checks_helper_sends_and_decodes_the_report() {
    let result = json!({
        "report": {"output": "/media/out.mp4", "sequence": 1, "revision": 7, "frame_count": 60},
        "checks": [{"id": 2, "check": "cam", "status": "open", "result": "pass",
                    "frames": [0, 60]}],
        "summary": {"pass": 1, "fail": 0, "unverifiable": 0}
    });
    let input = format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "result": result}));
    let mut output = Vec::new();
    let checks = {
        let mut client = Client::new(Cursor::new(input), &mut output);
        client
            .checks(PathBuf::from("/media/out.mp4"), Some(1), vec![2])
            .expect("checks")
    };
    assert_eq!(checks.report().output, "/media/out.mp4");
    assert_eq!(checks.checks()[0].id, 2);
    assert_eq!(checks.summary().pass, 1);

    let request: Request = serde_json::from_slice(&output).expect("request");
    assert_eq!(request.method, "annotation.check");
    assert_eq!(request.params["report"], "/media/out.mp4");
    assert_eq!(request.params["sequence"], 1);
    assert_eq!(request.params["id"], json!([2]));
}

#[test]
fn analysis_add_round_trips_words_and_returns_an_address() {
    let call = Call::AnalysisAdd {
        asset: 1,
        words: vec![Word {
            text: "take".to_string(),
            start: Seconds::from_integer(0),
            end: Seconds::from_integer(1),
        }],
    };
    let params = call.params().expect("params");
    assert_eq!(params["asset"], 1);
    assert_eq!(params["words"][0]["text"], "take");
    assert_eq!(params["words"][0]["start"], "0/1");
    assert_eq!(Call::decode("analysis.add", params).expect("decode"), call);

    let (reply, output) = exchange(&mut Fake::new(7), call);
    let Reply::Analysis(hash) = reply.expect("analysis") else {
        panic!("expected an analysis hash");
    };
    assert!(hash.hash.starts_with("t1-"), "{hash:?}");
    let output = String::from_utf8(output).expect("utf-8");
    let response: Value =
        serde_json::from_str(output.lines().next().expect("one response")).expect("json");
    assert_eq!(response["result"]["hash"], hash.hash);
}

#[test]
fn history_list_is_a_read_of_one_sequence() {
    // Absent `sequence` means the active one; the field is omitted, not null.
    let omitted = Call::HistoryList { sequence: None };
    let params = omitted.params().expect("params");
    assert!(params.get("sequence").is_none(), "{params}");
    assert_eq!(
        Call::decode("history.list", json!({})).expect("decode"),
        omitted
    );

    let (reply, _) = exchange(&mut Fake::new(4), Call::HistoryList { sequence: Some(2) });
    let Reply::History(list) = reply.expect("history") else {
        panic!("expected a history list");
    };
    assert_eq!(list.sequence, 2);
    assert_eq!(list.depth, 1);
    assert_eq!(list.entries.len(), 1);
    assert_eq!(list.entries[0].state, nle_core::HistoryEntryState::Done);
    assert_eq!(list.entries[0].desc, "split");
    assert_eq!(list.entries[0].playhead, 30);
}

#[test]
fn every_call_has_a_known_method_and_decodes() {
    let calls = all_calls();
    assert_eq!(
        nle_protocol::METHODS.len(),
        calls.len(),
        "the sample list must cover every call"
    );
    for call in calls {
        assert!(
            nle_protocol::METHODS.contains(&call.method()),
            "{} is missing from METHODS",
            call.method()
        );
        let params = call.params().expect("params");
        assert_eq!(
            Call::decode(call.method(), params).expect("decode"),
            call,
            "{} must survive encode/decode",
            call.method()
        );
    }
}

#[test]
fn timeline_edl_is_a_plain_string_reply() {
    let (reply, _) = exchange(&mut Fake::new(0), Call::TimelineEdl { track: Some(1) });
    let text = match reply.expect("edl") {
        Reply::Edl(text) => text,
        other => panic!("expected an EDL, got {other:?}"),
    };
    assert_eq!(text, "TITLE: fake Some(1)");
}

/// A named canvas is a wire spelling; the model still stores width/height.
#[test]
fn a_sequence_canvas_is_a_wire_preset_name() {
    let call = Call::SequenceAdd {
        base_revision: 1,
        name: "Vertical".into(),
        fps: None,
        video: None,
        canvas: Some(CanvasPreset::Portrait9x16),
        fit: None,
        preset: None,
    };
    let params = call.params().expect("params");
    assert_eq!(params["canvas"], "9x16");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);

    // Omitted is absent, not a default canvas.
    let omitted =
        Call::decode("sequence.add", json!({"base_revision": 1, "name": "Plain"})).expect("decode");
    assert!(matches!(omitted, Call::SequenceAdd { canvas: None, .. }));
}

/// The fit is an additive summary field and a CAS call of its own.
#[test]
fn a_sequence_fit_round_trips_on_the_summary_and_call() {
    let call = Call::SequenceFit {
        base_revision: 1,
        id: 2,
        fit: Fit::Cover,
    };
    let params = call.params().expect("params");
    assert_eq!(params["fit"], "cover");
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);

    let summary = SequenceSummary {
        fit: Fit::Contain,
        ..summary(1, "A")
    };
    let value = serde_json::to_value(&summary).expect("summary");
    assert_eq!(value["fit"], "contain");
    let mut old = value;
    old.as_object_mut().expect("object").remove("fit");
    let parsed: SequenceSummary = serde_json::from_value(old).expect("old summary");
    assert_eq!(parsed.fit, Fit::Stretch);
}

/// The intent catalog is additive: propose carries the typed plan/actions/
/// expectations, lifecycle calls carry an id, and apply returns the applied
/// intent plus the normal outcome.
#[test]
fn intent_calls_round_trip_and_apply_returns_the_outcome() {
    let call = Call::IntentPropose {
        expert: "clip".into(),
        expert_version: "0.1".into(),
        sequence: 0,
        title: "Cut the opener".into(),
        brief: "keep the best take".into(),
        scope: IntentScope::default(),
        sequence_plan: Some(IntentSequence::Create {
            name: "Vertical".into(),
            fps: Some(Seconds::from_integer(30)),
            video: None,
            canvas: None,
            fit: None,
            preset: None,
        }),
        payload: json!({"candidate": 2}),
        actions: vec![Action::Split { track: 0, at: 1.0 }],
        expectations: Vec::new(),
        artifacts: Vec::new(),
        base_revision: 7,
    };
    let params = call.params().expect("params");
    assert_eq!(params["expert"], "clip");
    assert_eq!(params["sequence_plan"]["kind"], "create");
    assert_eq!(params["actions"][0]["action"], "split");
    assert_eq!(params["base_revision"], 7);
    assert_eq!(Call::decode(call.method(), params).expect("decode"), call);

    let (reply, _) = exchange(&mut Fake::new(7), call);
    let Reply::Intent(intent) = reply.expect("propose") else {
        panic!("expected an intent");
    };
    assert_eq!(intent.state, nle_core::IntentState::Proposed);

    // An agent may propose but never approve or skip.
    let agent = Call::IntentApprove {
        id: 1,
        by: Actor::Agent("clip/0.1".into()),
    };
    let (reply, _) = exchange(&mut Fake::new(7), agent);
    assert!(reply.is_err(), "an agent must not approve");

    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::IntentApprove {
            id: 1,
            by: Actor::Human,
        },
    );
    let Reply::Intent(intent) = reply.expect("approve") else {
        panic!("expected an intent");
    };
    assert_eq!(intent.state, nle_core::IntentState::Approved);

    let (reply, _) = exchange(&mut Fake::new(7), Call::IntentPreview { id: 1 });
    assert!(matches!(reply, Ok(Reply::Preview(ref preview)) if preview.outcome.changed));

    let (reply, _) = exchange(
        &mut Fake::new(7),
        Call::IntentApply {
            id: 1,
            base_revision: 7,
        },
    );
    let Reply::IntentApply(applied) = reply.expect("apply") else {
        panic!("expected an intent apply");
    };
    assert_eq!(applied.intent.state, nle_core::IntentState::Applied);
    assert_eq!(applied.outcome.revision, 8);
}

#[test]
fn the_intent_client_decodes_a_summary_list() {
    let summary = nle_protocol::IntentSummary::from(&sample_intent(3));
    let result = json!({"intents": [summary]});
    let input = format!("{}\n", json!({"jsonrpc": "2.0", "id": 1, "result": result}));
    let mut client = Client::new(Cursor::new(input), Vec::new());
    let list = client.intents(Some(1)).expect("intent list");
    assert_eq!(list.intents.len(), 1);
    assert_eq!(list.intents[0].id, 3);
    assert_eq!(list.intents[0].expert, "clip");
    assert_eq!(list.intents[0].actions, 0);
}

#[test]
fn analysis_windows_are_rational_and_absent_options_are_omitted() {
    let detect = Call::AnalysisDetect {
        asset: 1,
        start: None,
        duration: Some(Seconds::new(3, 2)),
        fps: None,
        width: Some(8),
        height: Some(6),
        labels: vec!["red".to_string()],
        min_confidence: None,
        analyzer: Some("bundled".to_string()),
    };
    let params = detect.params().expect("params");
    assert!(params.get("start").is_none(), "{params}");
    assert_eq!(params["duration"], "3/2");
    assert!(params.get("fps").is_none(), "{params}");
    assert!(params.get("min_confidence").is_none(), "{params}");
    assert_eq!(Call::decode("analysis.detect", params).unwrap(), detect);

    let audio = Call::AnalysisAudio {
        asset: 1,
        start: None,
        duration: None,
        window: Some(Seconds::new(1, 10)),
        sample_rate: None,
        channels: None,
        analyzer: None,
    };
    let params = audio.params().expect("params");
    assert!(params.get("analyzer").is_none(), "{params}");
    assert_eq!(params["window"], "1/10");
    assert_eq!(Call::decode("analysis.audio", params).unwrap(), audio);

    let list = Call::AnalysisList { kind: None };
    let params = list.params().expect("params");
    assert!(params.get("kind").is_none(), "{params}");
    assert_eq!(Call::decode("analysis.list", params).unwrap(), list);
}

#[test]
fn analysis_list_and_get_round_trip_through_a_handler() {
    use nle_protocol::AnalysisKind;

    let (reply, _) = exchange(
        &mut Fake::new(3),
        Call::AnalysisList {
            kind: Some(AnalysisKind::Product),
        },
    );
    let Reply::AnalysisList(list) = reply.expect("list") else {
        panic!("expected an analysis list");
    };
    assert_eq!(list.items.len(), 1);
    assert!(matches!(
        list.items[0],
        nle_protocol::AnalysisSummary::Product { .. }
    ));

    let (reply, _) = exchange(
        &mut Fake::new(3),
        Call::AnalysisGet {
            hash: "t1-0000000000000000".to_string(),
        },
    );
    let Reply::AnalysisRecord(record) = reply.expect("get") else {
        panic!("expected an analysis record");
    };
    assert!(matches!(
        record,
        nle_protocol::AnalysisRecord::Transcript { .. }
    ));
}

#[test]
fn analysis_run_names_its_input_and_omits_absent_options() {
    let frames = Call::AnalysisRun {
        asset: 1,
        input: "frames".to_string(),
        start: None,
        duration: Some(Seconds::from_integer(2)),
        fps: Some(Seconds::new(30_000, 1001)),
        width: Some(64),
        height: Some(36),
        sample_rate: None,
        channels: None,
        window: None,
        task: "clip.frame_stats".to_string(),
        params: Some(json!({"min_face": 2})),
        analyzer: Some("expert".to_string()),
    };
    let params = frames.params().expect("params");
    assert_eq!(params["input"], "frames");
    assert_eq!(params["duration"], "2/1");
    assert_eq!(params["fps"], "30000/1001");
    assert_eq!(params["params"], json!({"min_face": 2}));
    for absent in ["start", "sample_rate", "channels", "window"] {
        assert!(params.get(absent).is_none(), "{absent}: {params}");
    }
    assert_eq!(Call::decode("analysis.run", params).unwrap(), frames);

    // Audio carries the window; a frame-only field stays omitted.
    let audio = Call::AnalysisRun {
        asset: 1,
        input: "audio".to_string(),
        start: Some(Seconds::new(1, 2)),
        duration: None,
        fps: None,
        width: None,
        height: None,
        sample_rate: Some(8000),
        channels: Some(1),
        window: Some(Seconds::new(1, 4)),
        task: "clip.audio_stats".to_string(),
        params: None,
        analyzer: Some("expert".to_string()),
    };
    let params = audio.params().expect("params");
    assert_eq!(params["window"], "1/4");
    assert!(params.get("params").is_none(), "{params}");
    assert!(params.get("fps").is_none(), "{params}");
    assert_eq!(Call::decode("analysis.run", params).unwrap(), audio);

    let (reply, _) = exchange(&mut Fake::new(1), frames);
    let Reply::Analysis(hash) = reply.expect("analysis run") else {
        panic!("expected an analysis hash");
    };
    assert!(hash.hash.starts_with("a1-"), "{hash:?}");
}
