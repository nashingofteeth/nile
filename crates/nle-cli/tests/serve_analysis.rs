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

#[test]
fn analysis_detect_audio_list_and_get_over_the_protocol() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let detect = call(
        &mut serve,
        2,
        "analysis.detect",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "fps": "5/1",
            "width": 8,
            "height": 6,
            "labels": ["red"]
        })),
    );
    let detect_hash = detect["result"]["hash"]
        .as_str()
        .expect("detect hash")
        .to_string();
    assert!(detect_hash.starts_with("a1-"), "{detect}");

    let audio = call(
        &mut serve,
        3,
        "analysis.audio",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "window": "1/2",
            "sample_rate": 8000,
            "channels": 1
        })),
    );
    let audio_hash = audio["result"]["hash"]
        .as_str()
        .expect("audio hash")
        .to_string();
    assert!(audio_hash.starts_with("a1-"), "{audio}");

    // Analysis state is beside the project, not in it: the revision does not
    // move for a detect, an audio run, a list or a get.
    let after = call(&mut serve, 4, "hello", None);
    assert_eq!(after["result"]["revision"], revision);

    let listed = call(&mut serve, 5, "analysis.list", None);
    let items = listed["result"]["items"].as_array().expect("items");
    assert_eq!(items.len(), 2, "{listed}");
    let detect_item = items
        .iter()
        .find(|item| item["hash"] == json!(detect_hash))
        .expect("the detect product");
    assert_eq!(detect_item["kind"], "product");
    assert_eq!(detect_item["result"], "subject_boxes");
    assert_eq!(detect_item["frames"], 5, "1 s at 5 fps");
    assert_eq!(detect_item["analyzer"]["name"], "color-boxes");
    let audio_item = items
        .iter()
        .find(|item| item["hash"] == json!(audio_hash))
        .expect("the audio product");
    assert_eq!(audio_item["result"], "audio_levels");
    assert_eq!(audio_item["windows"], 2, "1 s in half-second windows");
    assert_eq!(audio_item["analyzer"]["name"], "audio-levels");

    let got = call(
        &mut serve,
        6,
        "analysis.get",
        Some(json!({"hash": detect_hash})),
    );
    assert_eq!(got["result"]["kind"], "product");
    assert_eq!(got["result"]["product"]["result"]["kind"], "subject_boxes");
    assert_eq!(got["result"]["product"]["version"], 2);
    assert_eq!(got["result"]["product"]["analyzer"]["name"], "color-boxes");

    let added = call(
        &mut serve,
        7,
        "analysis.add",
        Some(json!({
            "asset": 1,
            "words": [{"text": "hello", "start": "0/1", "end": "1/2"}]
        })),
    );
    let transcript_hash = added["result"]["hash"]
        .as_str()
        .expect("transcript hash")
        .to_string();
    assert!(transcript_hash.starts_with("t1-"), "{added}");

    let all = call(&mut serve, 8, "analysis.list", None);
    assert_eq!(all["result"]["items"].as_array().expect("items").len(), 3);
    let only_products = call(
        &mut serve,
        9,
        "analysis.list",
        Some(json!({"kind": "product"})),
    );
    assert!(
        only_products["result"]["items"]
            .as_array()
            .expect("items")
            .iter()
            .all(|item| item["kind"] == "product")
    );
    let only_transcripts = call(
        &mut serve,
        10,
        "analysis.list",
        Some(json!({"kind": "transcript"})),
    );
    let transcripts = only_transcripts["result"]["items"]
        .as_array()
        .expect("items");
    assert_eq!(transcripts.len(), 1);
    assert_eq!(transcripts[0]["hash"], transcript_hash);
    assert_eq!(transcripts[0]["asset"], 1);
    assert_eq!(transcripts[0]["words"], 1);

    let transcript = call(
        &mut serve,
        11,
        "analysis.get",
        Some(json!({"hash": transcript_hash})),
    );
    assert_eq!(transcript["result"]["kind"], "transcript");
    assert_eq!(transcript["result"]["transcript"]["asset"], 1);
    assert_eq!(
        transcript["result"]["transcript"]["words"]
            .as_array()
            .expect("words")
            .len(),
        1
    );

    // A request-side refusal is invalid params: an unknown kind, a path-like
    // address, an absent address and an unknown asset.
    for (id, method, params) in [
        (12, "analysis.list", json!({"kind": "bogus"})),
        (13, "analysis.get", json!({"hash": "../nile.json"})),
        (14, "analysis.get", json!({"hash": "t1-0000000000000000"})),
        (15, "analysis.get", json!({"hash": "a1-0000000000000000"})),
        (
            16,
            "analysis.detect",
            json!({
                "asset": 99,
                "duration": "1/1",
                "fps": "5/1",
                "labels": ["red"]
            }),
        ),
    ] {
        let refused = call(&mut serve, id, method, Some(params));
        assert_eq!(refused["error"]["code"], -32602, "{refused}");
    }

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}

#[cfg(unix)]
fn analyzer_script(sandbox: &Sandbox, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = sandbox.file(name);
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\n{body}\nexec \"{}\" analysis-analyzer\n",
            env!("CARGO_BIN_EXE_nile")
        ),
    )
    .expect("write the analyzer script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

#[cfg(unix)]
#[test]
fn the_allowlist_gates_external_analyzers_for_detect_and_audio() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let script = analyzer_script(&sandbox, "external-analyzer.sh", "");
    let allow = json!({"external": script}).to_string();
    let mut serve = sandbox.serve_with_env(&[("NILE_ANALYZER_ALLOW", &allow)]);

    let unknown = call(
        &mut serve,
        1,
        "analysis.detect",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "fps": "5/1",
            "labels": ["red"],
            "analyzer": "missing"
        })),
    );
    assert_eq!(unknown["error"]["code"], -32602);
    assert!(
        unknown["error"]["message"]
            .as_str()
            .expect("message")
            .contains("NILE_ANALYZER_ALLOW"),
        "{unknown}"
    );

    // A path-like value is refused even when it points at the configured
    // executable: the request names a key, not an executable.
    let path_like = script.display().to_string();
    let refused = call(
        &mut serve,
        2,
        "analysis.detect",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "fps": "5/1",
            "labels": ["red"],
            "analyzer": path_like
        })),
    );
    assert_eq!(refused["error"]["code"], -32602);
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("not a path"),
        "{refused}"
    );

    let detect = call(
        &mut serve,
        3,
        "analysis.detect",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "fps": "5/1",
            "width": 8,
            "height": 6,
            "labels": ["red"],
            "analyzer": "external"
        })),
    );
    assert!(
        detect["result"]["hash"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("a1-")),
        "{detect}"
    );

    // The same allowlisted executable may run the audio task.
    let audio = call(
        &mut serve,
        4,
        "analysis.audio",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "window": "1/2",
            "sample_rate": 8000,
            "channels": 1,
            "analyzer": "external"
        })),
    );
    assert!(
        audio["result"]["hash"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("a1-")),
        "{audio}"
    );

    // The bundled analyzer needs no entry.
    let bundled = call(
        &mut serve,
        5,
        "analysis.detect",
        Some(json!({
            "asset": 1,
            "duration": "1/1",
            "fps": "5/1",
            "labels": ["red"],
            "analyzer": "bundled"
        })),
    );
    assert_eq!(
        bundled["error"],
        serde_json::Value::Null,
        "bundled must stay allowed: {bundled}"
    );

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}

#[cfg(unix)]
#[test]
fn a_slow_detector_does_not_block_a_second_connection() {
    use std::process::Child;
    use std::time::{Duration, Instant};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let marker = sandbox.file("detector-started");
    let script = analyzer_script(
        &sandbox,
        "slow-analyzer.sh",
        &format!("touch \"{}\"\nsleep 2", marker.display()),
    );
    let allow = json!({"slow": script}).to_string();
    let socket = nle_store::state::session_socket_path(&sandbox.file(common::P));
    let _server = Guard(Some(common::spawn_socket_server(
        &sandbox,
        &[("NILE_ANALYZER_ALLOW", &allow)],
    )));

    let mut detector = common::socket_client(&socket, Duration::from_secs(20));
    detector.hello().expect("detector hello");
    let mut watcher = common::socket_client(&socket, Duration::from_secs(20));
    watcher.hello().expect("watcher hello");

    let (started, detected) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = detector.detect_subjects(
            1,
            None,
            Some(Seconds::from_integer(1)),
            Some(Seconds::from_integer(5)),
            Some(8),
            Some(6),
            vec!["red".to_string()],
            None,
            Some("slow".to_string()),
        );
        started.send(()).ok();
        result
    });

    // Wait for the detector child to start, so `show` races a run that is
    // definitely in flight rather than one that may not have been dispatched.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "the detector never started");
    let start = Instant::now();
    let project = watcher.show().expect("project.show during detection");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "project.show waited {elapsed:?} for the detector"
    );
    assert!(
        detected.try_recv().is_err(),
        "the detector finished before the concurrent read; make the script slower"
    );
    assert_eq!(project.active_id(), 1);

    let hash = worker.join().expect("join the detector").expect("detect");
    assert!(hash.hash.starts_with("a1-"), "{hash:?}");
}

#[cfg(unix)]
#[test]
fn socket_analysis_adopts_a_foreign_project_write() {
    use std::process::Child;
    use std::time::Duration;

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let socket = nle_store::state::session_socket_path(&sandbox.file(common::P));
    let _server = Guard(Some(common::spawn_socket_server(&sandbox, &[])));
    let mut client = common::socket_client(&socket, Duration::from_secs(20));
    client.hello().expect("hello");

    // A one-shot CLI import adds asset #4 while the socket server is live.
    sandbox.ok(&["import", "wide169.mp4"]);
    let hash = client
        .detect_subjects(
            4,
            Some(Seconds::from_integer(0)),
            Some(Seconds::from_integer(1)),
            Some(Seconds::from_integer(5)),
            Some(8),
            Some(6),
            vec!["blue".to_string()],
            None,
            None,
        )
        .expect("analysis.detect adopts the foreign asset");
    assert!(hash.hash.starts_with("a1-"), "{hash:?}");
}

#[test]
fn analysis_get_reports_a_corrupt_record_as_internal() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let dir = nle_store::state::state_dir(&sandbox.file(common::P)).join("analysis/transcripts");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("t1-0000000000000000"),
        r#"{"version":99,"asset":1,"words":[]}"#,
    )
    .unwrap();
    let mut serve = sandbox.serve();
    let reply = call(
        &mut serve,
        1,
        "analysis.get",
        Some(json!({"hash": "t1-0000000000000000"})),
    );
    assert_eq!(reply["error"]["code"], -32603, "{reply}");
}

/// A stored record can be up to 256 MiB, but `analysis.get` carries one wire
/// line. The file-size gate must refuse it before reading or deserializing:
/// a sparse file makes the allocation bug fast to reproduce.
#[test]
fn an_over_large_analysis_record_is_rejected_without_full_allocation() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let root = nle_store::state::state_dir(&sandbox.file(common::P)).join("analysis");
    let mut serve = sandbox.serve();
    for (id, (dir, prefix)) in [("products", "a1"), ("transcripts", "t1")]
        .into_iter()
        .enumerate()
    {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let hash = format!("{prefix}-0000000000000001");
        let file = std::fs::File::create(dir.join(&hash)).unwrap();
        file.set_len(49 * 1024 * 1024).unwrap();
        drop(file);
        let reply = call(
            &mut serve,
            id as u64 + 1,
            "analysis.get",
            Some(json!({"hash": hash})),
        );
        assert_eq!(reply["error"]["code"], -32603, "{reply}");
        let message = reply["error"]["message"].as_str().unwrap_or_default();
        assert!(
            message.contains("too large for one wire line"),
            "the size gate, not a parse error, refuses {hash}: {reply}"
        );
    }
}

/// A valid transcript padded with trailing JSON whitespace past the wire cap
/// would be listed without the metadata gate; `analysis.list` must skip it
/// before parsing, and `analysis.get` must refuse it cheaply.
#[test]
fn analysis_list_skips_an_oversized_record_without_loading_it() {
    use std::io::Write as _;

    let sandbox = Sandbox::new();
    sandbox.base();
    sandbox.write(
        "take.json",
        r#"{"words":[{"text":"hello","start":"0/1","end":"1/1"}]}"#,
    );
    let hash = sandbox
        .ok(&["analysis", "import", "--asset", "1", "take.json"])
        .trim()
        .to_string();
    let path = nle_store::state::state_dir(&sandbox.file(common::P))
        .join("analysis/transcripts")
        .join(&hash);
    let mut file = std::fs::OpenOptions::new()
        .append(true)
        .open(&path)
        .unwrap();
    let spaces = vec![b' '; 64 * 1024];
    let mut remaining = 49 * 1024 * 1024usize;
    while remaining > 0 {
        let n = remaining.min(spaces.len());
        file.write_all(&spaces[..n]).unwrap();
        remaining -= n;
    }
    drop(file);

    let mut serve = sandbox.serve();
    let list = call(
        &mut serve,
        1,
        "analysis.list",
        Some(json!({"kind": "transcript"})),
    );
    assert!(
        list["result"]["items"].as_array().unwrap().is_empty(),
        "the oversized record is skipped without parsing: {list}"
    );
    let got = call(&mut serve, 2, "analysis.get", Some(json!({"hash": hash})));
    assert_eq!(got["error"]["code"], -32603, "{got}");
    assert!(
        got["error"]["message"]
            .as_str()
            .is_some_and(|m| m.contains("too large for one wire line")),
        "{got}"
    );
}
