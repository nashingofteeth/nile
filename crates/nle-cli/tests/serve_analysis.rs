//! `nile serve` annotation and analysis methods: storing transcripts,
//! listing annotations and reading a render report without writing.

mod common;

use common::Sandbox;
use common::rpc::call;
use nle_core::Seconds;
use nle_core::analysis::Word;
use serde_json::json;

#[test]
fn annotation_list_and_add_over_the_protocol() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let empty = call(&mut serve, 2, "annotation.list", None);
    assert_eq!(empty["result"]["sequence"], 1);
    assert!(
        empty["result"]["annotations"]
            .as_array()
            .expect("annotations")
            .is_empty()
    );

    let applied = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "annotation_add",
                "anchor": {
                    "on": "source",
                    "source": {"of": "asset", "id": 1},
                    "time": "1/2"
                },
                "kind": {"kind": "note", "text": "check the cut"}
            }]
        })),
    );
    assert_eq!(applied["result"]["changed"], true);
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    assert_eq!(event["params"]["revision"], revision + 1);

    let listed = call(
        &mut serve,
        4,
        "annotation.list",
        Some(json!({"sequence": 1})),
    );
    let annotations = listed["result"]["annotations"]
        .as_array()
        .expect("annotations");
    assert_eq!(annotations.len(), 1);
    assert_eq!(annotations[0]["kind"]["text"], "check the cut");
    assert_eq!(annotations[0]["anchor"]["source"]["id"], 1);
    assert_eq!(annotations[0]["status"], "open");

    let missing = call(
        &mut serve,
        5,
        "annotation.list",
        Some(json!({"sequence": 99})),
    );
    assert_eq!(missing["error"]["code"], -32602);

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
    assert!(sandbox.ok(&["annotation", "ls"]).contains("check the cut"));
}

#[test]
fn analysis_add_stores_a_transcript_and_words_complete_reads_it() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let hash = serve
        .client()
        .add_transcript(
            1,
            vec![Word {
                text: "hello".to_string(),
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
            }],
        )
        .expect("analysis.add");
    assert!(hash.hash.starts_with("t1-"), "{hash:?}");

    // Analysis state is not a project write: the revision does not move.
    let after = call(&mut serve, 2, "hello", None);
    assert_eq!(after["result"]["revision"], revision);

    let applied = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "annotation_add_at",
                "track": 0,
                "at": 0.0,
                "to": 2.0,
                "kind": {
                    "kind": "expectation",
                    "expect": {
                        "check": "words_complete",
                        "min_coverage": 1.0,
                        "transcript": hash.hash
                    }
                }
            }]
        })),
    );
    assert_eq!(applied["result"]["depth"], 1);
    let revision = applied["result"]["revision"].as_u64().expect("revision");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");

    // Export after the expectation so the report's revision matches.
    sandbox.export("words.mp4");
    let out = sandbox.file("words.mp4").display().to_string();
    let checked = call(
        &mut serve,
        4,
        "annotation.check",
        Some(json!({"report": out})),
    );
    assert_eq!(
        checked["result"]["checks"][0]["check"], "words_complete",
        "{checked}"
    );
    assert_eq!(
        checked["result"]["checks"][0]["result"], "pass",
        "{checked}"
    );
    assert_eq!(checked["result"]["summary"]["pass"], 1);

    // A missing asset is invalid params, not a store failure.
    let bad = call(
        &mut serve,
        5,
        "analysis.add",
        Some(json!({"asset": 99, "words": []})),
    );
    assert_eq!(bad["error"]["code"], -32602);

    // The check is a read: the revision is still the one after the add.
    let final_hello = call(&mut serve, 6, "hello", None);
    assert_eq!(final_hello["result"]["revision"], revision);
}

#[test]
fn annotation_check_reads_a_report_without_writing() {
    let sandbox = Sandbox::new();
    sandbox.base();
    // Export before serving: the report is an artifact of a render, and the
    // read must work on whatever is on disk.
    sandbox.export("out.mp4");
    let out = sandbox.file("out.mp4");
    let out_text = out.display().to_string();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    // One expectation covering the first clip (red, asset #1) at 0–2 s.
    let applied = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "annotation_add_at",
                "track": 0,
                "at": 0.0,
                "to": 2.0,
                "kind": {
                    "kind": "expectation",
                    "expect": {"check": "cam", "asset": 1}
                }
            }]
        })),
    );
    assert_eq!(applied["result"]["depth"], 1);
    let after = applied["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after, revision + 1);
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");

    let listed = call(&mut serve, 3, "annotation.list", None);
    let id = listed["result"]["annotations"][0]["id"]
        .as_u64()
        .expect("annotation id");

    // A relative path is refused even when it names the file beside the
    // server's cwd: the server cannot know the client's cwd.
    let relative = call(
        &mut serve,
        4,
        "annotation.check",
        Some(json!({"report": "out.mp4"})),
    );
    assert_eq!(relative["error"]["code"], -32602);
    assert!(
        relative["error"]["message"]
            .as_str()
            .expect("error message")
            .contains("must be absolute"),
        "{relative}"
    );

    // Absolute report named as the exported video; sequence and id omitted.
    let checked = call(
        &mut serve,
        5,
        "annotation.check",
        Some(json!({"report": out_text})),
    );
    assert_eq!(checked["result"]["report"]["sequence"], 1);
    assert!(
        checked["result"]["report"]["frame_count"]
            .as_i64()
            .is_some_and(|frames| frames > 0),
        "{checked}"
    );
    assert_eq!(checked["result"]["checks"][0]["id"], id);
    assert_eq!(checked["result"]["checks"][0]["check"], "cam");
    assert_eq!(checked["result"]["checks"][0]["status"], "open");
    assert_eq!(checked["result"]["checks"][0]["result"], "pass");
    assert_eq!(checked["result"]["checks"][0]["frames"], json!([0, 60]));
    assert!(
        checked["result"]["checks"][0].get("detail").is_none(),
        "a clean pass has no caveat: {checked}"
    );
    assert_eq!(
        checked["result"]["summary"],
        json!({"pass": 1, "fail": 0, "unverifiable": 0})
    );

    // The sidecar path is the other accepted spelling.
    let from_sidecar = call(
        &mut serve,
        6,
        "annotation.check",
        Some(json!({"report": format!("{out_text}.report.json"), "sequence": 1})),
    );
    assert_eq!(from_sidecar["result"], checked["result"]);

    // An id filter selects one annotation; a stale id selects nothing.
    let one = call(
        &mut serve,
        7,
        "annotation.check",
        Some(json!({"report": out_text, "id": [id]})),
    );
    assert_eq!(one["result"]["checks"].as_array().expect("checks").len(), 1);
    let none = call(
        &mut serve,
        8,
        "annotation.check",
        Some(json!({"report": out_text, "id": [99]})),
    );
    assert!(
        none["result"]["checks"]
            .as_array()
            .expect("checks")
            .is_empty()
    );
    assert_eq!(none["result"]["summary"]["pass"], 0);

    // The typed helper decodes the same reply.
    let typed = {
        let mut client = serve.client();
        client
            .checks(out.clone(), Some(1), Vec::new())
            .expect("typed checks")
    };
    assert_eq!(
        serde_json::to_value(&typed).expect("check report json"),
        checked["result"]
    );

    // A read leaves the model alone: no revision bump, no undo entry and no
    // event. Reading hello here also proves no event was queued — it would
    // have arrived before this response.
    let after_read = call(&mut serve, 9, "hello", None);
    assert_eq!(after_read["result"]["revision"], after);
    assert_eq!(after_read["result"]["depth"], 1);

    // A report of another sequence is refused, not answered with a fake pass.
    let mismatch = call(
        &mut serve,
        10,
        "annotation.check",
        Some(json!({"report": out_text, "sequence": 2})),
    );
    assert_eq!(mismatch["error"]["code"], -32602);
    let message = mismatch["error"]["message"]
        .as_str()
        .expect("error message");
    assert!(message.contains("#2"), "{message}");
    assert!(message.contains("#1"), "{message}");

    // A missing report is the request's fault, not a server failure.
    let missing = call(
        &mut serve,
        11,
        "annotation.check",
        Some(json!({"report": sandbox.file("missing.mp4").display().to_string()})),
    );
    assert_eq!(missing["error"]["code"], -32602);
    assert!(
        missing["error"]["message"]
            .as_str()
            .expect("error message")
            .contains("does not exist"),
        "{missing}"
    );

    // Refusals are reads too: serving continues, and the next call answers.
    let show = call(&mut serve, 12, "project.show", None);
    assert_eq!(show["result"]["revision"], after);

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");

    // From a cwd that does not hold the artifact, a relative path is still
    // refused and the absolute one still resolves to the same file.
    std::fs::create_dir_all(sandbox.file("elsewhere")).expect("mkdir");
    let mut elsewhere = sandbox.serve_in(&sandbox.file("elsewhere"));
    let relative = call(
        &mut elsewhere,
        1,
        "annotation.check",
        Some(json!({"report": "out.mp4"})),
    );
    assert_eq!(relative["error"]["code"], -32602);
    assert!(
        relative["error"]["message"]
            .as_str()
            .expect("error message")
            .contains("must be absolute"),
        "{relative}"
    );
    let absolute = call(
        &mut elsewhere,
        2,
        "annotation.check",
        Some(json!({"report": out_text})),
    );
    assert_eq!(absolute["result"]["checks"][0]["result"], "pass");
    assert_eq!(absolute["result"], checked["result"]);
    let status = elsewhere.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}
