//! `analysis.run`: an allowlisted analyzer's own task over the wire.
//!
//! The job path is shared with `analysis.detect`/`audio`; these tests pin the
//! external task's handshake, allowlist, product shape and non-blocking run.

mod common;

use common::Sandbox;
use common::rpc::call;
use serde_json::json;

/// A script that answers the sidecar protocol however `body` says. Used for
/// the v3 refusal; the allowlisted external-task tests exec the real child.
#[cfg(unix)]
fn shell_script(sandbox: &Sandbox, name: &str, body: &str) -> std::path::PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let path = sandbox.file(name);
    std::fs::write(&path, body).expect("write the analyzer script");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

#[cfg(unix)]
#[test]
fn analysis_run_stores_an_allowlisted_external_product() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let script = shell_script(
        &sandbox,
        "external-task.sh",
        &format!(
            "#!/bin/sh\nexec \"{}\" analysis-analyzer --external-task clip.frame_stats --external-task clip.audio_stats\n",
            env!("CARGO_BIN_EXE_nile")
        ),
    );
    let allow = json!({"expert": script}).to_string();
    let mut serve = sandbox.serve_with_env(&[("NILE_ANALYZER_ALLOW", &allow)]);
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let frames = json!({
        "asset": 1,
        "input": "frames",
        "duration": "1/1",
        "fps": "5/1",
        "width": 8,
        "height": 6,
        "task": "clip.frame_stats",
        "params": {"min_face": 1},
        "analyzer": "expert"
    });

    // The allowlist key is required, and it may not name the bundled child.
    let mut missing = frames.clone();
    missing.as_object_mut().unwrap().remove("analyzer");
    let refused = call(&mut serve, 2, "analysis.run", Some(missing));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("NILE_ANALYZER_ALLOW"),
        "{refused}"
    );
    let mut bundled = frames.clone();
    bundled["analyzer"] = json!("bundled");
    let refused = call(&mut serve, 3, "analysis.run", Some(bundled));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("expert tasks"),
        "{refused}"
    );

    // The analyzer advertises clip.frame_stats, not this task.
    let mut unknown = frames.clone();
    unknown["task"] = json!("clip.unknown");
    let refused = call(&mut serve, 4, "analysis.run", Some(unknown));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("does not advertise clip.unknown"),
        "{refused}"
    );

    let run = call(&mut serve, 5, "analysis.run", Some(frames.clone()));
    let hash = run["result"]["hash"]
        .as_str()
        .unwrap_or_else(|| panic!("external hash: {run}"))
        .to_string();
    assert!(hash.starts_with("a1-"), "{run}");

    // An audio task gets the host-normalized window, not a rational.
    let audio = call(
        &mut serve,
        6,
        "analysis.run",
        Some(json!({
            "asset": 1,
            "input": "audio",
            "duration": "1/1",
            "window": "1/4",
            "sample_rate": 8000,
            "channels": 1,
            "task": "clip.audio_stats",
            "analyzer": "expert"
        })),
    );
    let audio_hash = audio["result"]["hash"]
        .as_str()
        .unwrap_or_else(|| panic!("external audio hash: {audio}"))
        .to_string();

    // Analysis stays beside the project: no revision bump.
    let after = call(&mut serve, 7, "hello", None);
    assert_eq!(after["result"]["revision"], revision);

    let listed = call(
        &mut serve,
        8,
        "analysis.list",
        Some(json!({"kind": "product"})),
    );
    let items = listed["result"]["items"].as_array().expect("items");
    let frame_item = items
        .iter()
        .find(|item| item["hash"] == json!(hash))
        .expect("the external frame product");
    assert_eq!(frame_item["result"], "external");
    assert_eq!(frame_item["schema"], "clip.frame_stats");
    assert_eq!(frame_item["version"], 2);
    assert_eq!(frame_item["analyzer"]["name"], "nile-builtin");
    assert!(frame_item.get("frames").is_none(), "{frame_item}");
    let audio_item = items
        .iter()
        .find(|item| item["hash"] == json!(audio_hash))
        .expect("the external audio product");
    assert_eq!(audio_item["schema"], "clip.audio_stats");

    let got = call(&mut serve, 9, "analysis.get", Some(json!({"hash": hash})));
    let product = &got["result"]["product"];
    assert_eq!(got["result"]["kind"], "product");
    assert_eq!(product["result"]["kind"], "external");
    assert_eq!(product["result"]["schema"], "clip.frame_stats");
    assert_eq!(
        product["result"]["data"],
        json!({"frames": 5, "width": 8, "height": 6, "params": {"min_face": 1}})
    );

    let got_audio = call(
        &mut serve,
        10,
        "analysis.get",
        Some(json!({"hash": audio_hash})),
    );
    assert_eq!(
        got_audio["result"]["product"]["result"]["data"]["window_samples"],
        2000
    );
    assert_eq!(
        got_audio["result"]["product"]["result"]["data"]["samples"],
        8000
    );

    // A malformed input or a frame-only field on an audio run is the caller's.
    let mut bad_input = frames.clone();
    bad_input["input"] = json!("pixels");
    let refused = call(&mut serve, 11, "analysis.run", Some(bad_input));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    let mut bad_audio = json!({
        "asset": 1, "input": "audio", "duration": "1/1", "fps": "5/1",
        "task": "clip.audio_stats", "analyzer": "expert"
    });
    bad_audio["analyzer"] = json!("expert");
    let refused = call(&mut serve, 12, "analysis.run", Some(bad_audio));
    assert_eq!(refused["error"]["code"], -32602, "{refused}");

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}

#[cfg(unix)]
#[test]
fn a_sidecar_speaking_protocol_3_is_refused_by_the_v4_host() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let script = shell_script(
        &sandbox,
        "old-analyzer.sh",
        "#!/bin/sh\nread line\nprintf '%s\\n' '{\"id\":1,\"ok\":{\"protocol\":3,\"analyzer\":{\"name\":\"old\",\"version\":1},\"tasks\":[\"clip.frame_stats\"]}}'\n",
    );
    let allow = json!({"old": script}).to_string();
    let mut serve = sandbox.serve_with_env(&[("NILE_ANALYZER_ALLOW", &allow)]);
    let refused = call(
        &mut serve,
        1,
        "analysis.run",
        Some(json!({
            "asset": 1,
            "input": "frames",
            "duration": "1/1",
            "fps": "5/1",
            "width": 8,
            "height": 6,
            "task": "clip.frame_stats",
            "analyzer": "old"
        })),
    );
    assert_eq!(refused["error"]["code"], -32603, "{refused}");
    let message = refused["error"]["message"].as_str().expect("message");
    assert!(message.contains("protocol 3"), "{message}");
    assert!(message.contains("host speaks 4"), "{message}");
    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}

#[cfg(unix)]
#[test]
fn a_failing_analyzer_leaves_the_project_and_product_store_untouched() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let script = shell_script(&sandbox, "failing.sh", "#!/bin/sh\nexit 3\n");
    let allow = json!({"bad": script}).to_string();
    let mut serve = sandbox.serve_with_env(&[("NILE_ANALYZER_ALLOW", &allow)]);
    let revision = call(&mut serve, 1, "hello", None)["result"]["revision"]
        .as_u64()
        .expect("revision");
    let refused = call(
        &mut serve,
        2,
        "analysis.run",
        Some(json!({
            "asset": 1,
            "input": "frames",
            "duration": "1/1",
            "fps": "5/1",
            "width": 8,
            "height": 6,
            "task": "clip.frame_stats",
            "analyzer": "bad"
        })),
    );
    assert_eq!(refused["error"]["code"], -32603, "{refused}");
    assert_eq!(
        call(&mut serve, 3, "hello", None)["result"]["revision"],
        revision,
        "a failed analyzer does not touch the project"
    );
    let listed = call(
        &mut serve,
        4,
        "analysis.list",
        Some(json!({"kind": "product"})),
    );
    assert_eq!(
        listed["result"]["items"].as_array().unwrap().len(),
        0,
        "no product landed"
    );
    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");
}

#[cfg(unix)]
#[test]
fn a_slow_external_analyzer_does_not_block_a_second_connection() {
    use std::process::Child;
    use std::time::{Duration, Instant};

    use nle_core::Seconds;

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
    let marker = sandbox.file("external-started");
    let script = shell_script(
        &sandbox,
        "slow-external.sh",
        &format!(
            "#!/bin/sh\ntouch \"{}\"\nsleep 2\nexec \"{}\" analysis-analyzer --external-task clip.frame_stats\n",
            marker.display(),
            env!("CARGO_BIN_EXE_nile")
        ),
    );
    let allow = json!({"slow": script}).to_string();
    let socket = nle_store::state::session_socket_path(&sandbox.file(common::P));
    let _server = Guard(Some(common::spawn_socket_server(
        &sandbox,
        &[("NILE_ANALYZER_ALLOW", &allow)],
    )));

    let mut runner = common::socket_client(&socket, Duration::from_secs(20));
    runner.hello().expect("runner hello");
    let mut watcher = common::socket_client(&socket, Duration::from_secs(20));
    watcher.hello().expect("watcher hello");

    let (started, finished) = std::sync::mpsc::channel();
    let worker = std::thread::spawn(move || {
        let result = runner.analysis_run(
            1,
            "frames",
            None,
            Some(Seconds::from_integer(1)),
            Some(Seconds::from_integer(5)),
            Some(8),
            Some(6),
            None,
            None,
            None,
            "clip.frame_stats",
            None,
            "slow",
        );
        started.send(()).ok();
        result
    });

    // Wait for the child to start, so `show` races a run that is definitely in
    // flight rather than one that may not have been dispatched.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "the external analyzer never started");
    let start = Instant::now();
    let project = watcher.show().expect("project.show during an external run");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "project.show waited {elapsed:?} for the external analyzer"
    );
    assert!(
        finished.try_recv().is_err(),
        "the run finished before the concurrent read; make the script slower"
    );
    assert_eq!(project.active_id(), 1);

    let hash = worker.join().expect("join the run").expect("analysis.run");
    assert!(hash.hash.starts_with("a1-"), "{hash:?}");
}
