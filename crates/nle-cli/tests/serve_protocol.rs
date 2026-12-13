//! `nile serve` transport and action wiring: stdio/socket lifetimes, action
//! preview/apply batches, undo/redo, playhead and the shared register.

mod common;

use common::rpc::{active, call};
use common::{P, Sandbox};
use serde_json::{Value, json};

#[test]
fn protocol_server_round_trip() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    assert_eq!(hello["result"]["protocol"], 5);
    assert_eq!(
        hello["result"]["project_version"],
        nle_core::project::PROJECT_VERSION
    );
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    assert!(
        hello["result"]["methods"]
            .as_array()
            .expect("methods")
            .iter()
            .any(|m| m == "action.apply")
    );

    let show = call(&mut serve, 2, "project.show", None);
    let before = active(&show["result"])["timeline"]["tracks"][0]["segments"]
        .as_array()
        .expect("segments")
        .len();
    assert_eq!(show["result"]["revision"], revision);

    let edl = call(&mut serve, 3, "timeline.edl", None);
    let edl = edl["result"].as_str().expect("EDL string");
    assert!(edl.starts_with("edl://"), "{edl}");

    // Preview runs against a clone: live revision, no save.
    let preview = call(
        &mut serve,
        4,
        "action.preview",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "from": "1/2"
        })),
    );
    assert_eq!(preview["result"]["revision"], revision);
    assert_eq!(preview["result"]["changed"], true);
    let show = call(&mut serve, 5, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "preview did not save");
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        before,
        "preview did not change the timeline"
    );

    // Split: one undo entry, one project.changed event. Split has no core
    // playhead, so there is no playhead event.
    let applied = call(
        &mut serve,
        6,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "from": "1/2"
        })),
    );
    let after = applied["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after, revision + 1);
    assert_eq!(applied["result"]["depth"], 1);
    assert_eq!(applied["result"]["changed"], true);
    assert!(
        applied["result"].get("playhead").is_none(),
        "split has no explicit playhead"
    );
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    assert_eq!(event["params"]["revision"], after);

    let show = call(&mut serve, 7, "project.show", None);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        before + 1
    );

    // Undo restores the split's anchor and emits both events.
    let undone = call(&mut serve, 8, "undo", Some(json!({"base_revision": after})));
    assert_eq!(undone["result"]["revision"], after + 1);
    assert_eq!(undone["result"]["playhead"], "1/2");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "1/2");

    // A stale CAS and an unknown action field are errors, not disconnects.
    let stale = call(
        &mut serve,
        9,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 2.0}]
        })),
    );
    assert_eq!(stale["error"]["code"], -32001);

    let bad = call(
        &mut serve,
        10,
        "action.apply",
        Some(json!({
            "base_revision": after + 1,
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 1.0,
                "ripple": false,
                "segmnt": {}
            }]
        })),
    );
    assert_eq!(bad["error"]["code"], -32602);

    // Redo: the split is back, with both events.
    let redone = call(
        &mut serve,
        11,
        "redo",
        Some(json!({"base_revision": after + 1})),
    );
    assert_eq!(redone["result"]["revision"], after + 2);
    let _ = serve.read();
    let _ = serve.read();

    let status = serve.finish();
    assert!(status.success(), "nile serve exited: {status:?}");

    // The history sidecar is usable by the CLI after the server exits.
    let project: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        active(&project)["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        before + 1
    );
    sandbox.ok(&["undo"]);
    let project: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        active(&project)["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        before
    );
}

#[test]
fn batched_actions_are_one_undo_step() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let preview = call(
        &mut serve,
        2,
        "action.preview",
        Some(json!({
            "base_revision": revision,
            "actions": [
                {"action": "split", "track": 0, "at": 1.0},
                {"action": "split", "track": 0, "at": 1.5}
            ]
        })),
    );
    assert_eq!(preview["result"]["revision"], revision);
    assert_eq!(preview["result"]["changed"], true);
    assert!(
        preview["result"]["desc"]
            .as_str()
            .unwrap()
            .starts_with("batch:")
    );

    let applied = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [
                {"action": "split", "track": 0, "at": 1.0},
                {"action": "split", "track": 0, "at": 1.5}
            ]
        })),
    );
    let after = applied["result"]["revision"].as_u64().expect("revision");
    assert_eq!(after, revision + 2, "each action bumps the model revision");
    assert_eq!(applied["result"]["changed"], true);
    assert!(
        applied["result"]["desc"]
            .as_str()
            .unwrap()
            .starts_with("batch:")
    );
    assert_eq!(serve.read()["method"], "project.changed");

    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        5,
        "two cuts became four clips around the original three"
    );

    let undone = call(&mut serve, 5, "undo", Some(json!({"base_revision": after})));
    assert_eq!(undone["result"]["revision"], after + 1);
    assert_eq!(undone["result"]["changed"], true);
    let _ = serve.read(); // project.changed
    let _ = serve.read(); // playhead
    let show = call(&mut serve, 6, "project.show", None);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        3,
        "one undo reverses both actions"
    );

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn preview_reports_clamp_warnings() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let preview = call(
        &mut serve,
        2,
        "action.preview",
        Some(json!({
            "base_revision": revision,
            "actions": [{
                "action": "paste",
                "track": 0,
                "at": 6.0,
                "ripple": false,
                "segment": {"Clip": {
                    "id": 99,
                    "asset": 1,
                    "asset_in": "0/1",
                    "asset_out": "99/1",
                    "speed": "1/1",
                    "effects": []
                }}
            }]
        })),
    );
    assert_eq!(preview["result"]["changed"], true);
    let warnings = preview["result"]["warnings"].as_array().expect("warnings");
    assert!(
        warnings
            .iter()
            .any(|w| w.as_str().is_some_and(|s| s.contains("out 99"))),
        "{warnings:?}"
    );
    let diff = &preview["result"]["diff"];
    assert_eq!(diff["sequences"][0]["id"], 1);
    assert_eq!(diff["sequences"][0]["tracks"][0]["before_segments"], 3);
    assert_eq!(
        diff["sequences"][0]["tracks"][0]["after_segments"], 4,
        "the pasted clip is in the preview diff"
    );
    assert_eq!(preview["result"]["revision"], revision);
    let show = call(&mut serve, 3, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "preview did not save");

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn a_failed_batch_leaves_no_trace() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    for (id, actions) in [
        (
            2,
            json!([
                {"action": "split", "track": 0, "at": 1.0},
                {"action": "split", "track": 0, "at": 99.0}
            ]),
        ),
        (3, json!([])),
        (
            4,
            json!([
                {"action": "undo"},
                {"action": "split", "track": 0, "at": 1.0}
            ]),
        ),
    ] {
        let failed = call(
            &mut serve,
            id,
            "action.apply",
            Some(json!({"base_revision": revision, "actions": actions})),
        );
        assert_eq!(failed["error"]["code"], -32602, "{failed}");
    }

    let show = call(&mut serve, 5, "project.show", None);
    assert_eq!(show["result"]["revision"], revision);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        3,
        "the failed first action was rolled back"
    );

    assert!(serve.finish().success(), "serve exits cleanly");
}

/// A zero-speed `Segment::Clip` used to panic inside `Clip::duration`, killing
/// the stdio server (and latching a socket server read-only). It must be a
/// typed invalid-params refusal, and the session must stay writable.
#[test]
fn a_zero_speed_paste_is_rejected_without_poisoning_stdio() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let bad = json!({
        "base_revision": revision,
        "actions": [{
            "action": "paste",
            "track": 0,
            "at": 2.0,
            "ripple": true,
            "segment": {
                "Clip": {
                    "id": 9,
                    "asset": 1,
                    "asset_in": "0/1",
                    "asset_out": "4/1",
                    "speed": "0/1",
                    "effects": []
                }
            }
        }]
    });
    let preview = call(&mut serve, 2, "action.preview", Some(bad.clone()));
    assert_eq!(preview["error"]["code"], -32602, "{preview}");
    assert!(
        preview["error"]["message"]
            .as_str()
            .unwrap()
            .contains("speed must be positive"),
        "{preview}"
    );
    let apply = call(&mut serve, 3, "action.apply", Some(bad));
    assert_eq!(apply["error"]["code"], -32602, "{apply}");
    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "nothing was written");
    // The same session still accepts a normal edit.
    let split = call(
        &mut serve,
        5,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    assert_eq!(split["result"]["changed"], true, "{split}");
    assert!(serve.finish().success(), "the stdio server exits cleanly");
}

#[cfg(unix)]
#[test]
fn a_zero_speed_paste_does_not_latch_the_socket_server_read_only() {
    use std::time::Duration;

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let _server = KillOnDrop(common::spawn_socket_server(&sandbox, &[]));
    let socket = nle_core::state::session_socket_path(&sandbox.file(P));
    let mut client = common::socket_client(&socket, Duration::from_secs(5));
    let hello = client.hello().expect("hello");
    let bad = nle_core::Action::Paste {
        track: 0,
        at: 2.0,
        ripple: true,
        segment: Some(nle_core::timeline::Segment::Clip(
            nle_core::timeline::Clip {
                id: 9,
                asset: 1,
                asset_in: nle_core::Seconds::from_integer(0),
                asset_out: nle_core::Seconds::from_integer(4),
                speed: nle_core::Seconds::from_integer(0),
                effects: Vec::new(),
            },
        )),
    };
    let err = client
        .apply(hello.revision, vec![bad], None)
        .expect_err("a zero-speed paste is refused");
    match err {
        nle_protocol::ClientError::Server(error) => {
            assert_eq!(error.code, -32602, "{error:?}");
            assert!(
                error.message.contains("speed must be positive"),
                "{error:?}"
            );
        }
        other => panic!("expected a server error, got {other:?}"),
    }
    // A previous panic latched every write read-only; this session still
    // accepts one.
    let split = client
        .apply(
            hello.revision,
            vec![nle_core::Action::Split { track: 0, at: 1.0 }],
            None,
        )
        .expect("the server is still writable");
    assert!(split.changed);
}

#[cfg(unix)]
#[test]
fn socket_is_the_default_and_is_single_writer() {
    use std::io::BufReader;
    use std::os::unix::net::UnixStream;
    use std::process::{Child, Command, Stdio};
    use std::time::{Duration, Instant};

    struct ChildGuard(Option<Child>);
    impl ChildGuard {
        fn new(child: Child) -> Self {
            Self(Some(child))
        }
        fn kill(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }
    impl Drop for ChildGuard {
        fn drop(&mut self) {
            self.kill();
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let socket = nle_core::state::session_socket_path(&sandbox.file(P));
    let spawn = || {
        Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(sandbox.path())
            .args(["--project", P, "serve"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn nile serve")
    };
    let connect = |deadline: Instant| loop {
        match UnixStream::connect(&socket) {
            Ok(stream) => break stream,
            Err(_) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => panic!("connect {}: {e}", socket.display()),
        }
    };

    let mut first = ChildGuard::new(spawn());
    let stream = connect(Instant::now() + Duration::from_secs(5));
    let write = stream.try_clone().expect("clone");
    let mut a = nle_protocol::Client::new(BufReader::new(stream), write);
    let hello = a.hello().expect("hello");
    assert_eq!(hello.protocol, nle_protocol::PROTOCOL_VERSION);

    // A second connection sees the same handler and history: one shared
    // session, not a per-connection clone.
    let applied = a
        .apply(
            hello.revision,
            vec![nle_core::Action::Split { track: 0, at: 1.0 }],
            None,
        )
        .expect("split");
    let after = applied.revision;
    assert_eq!(after, hello.revision + 1);

    let stream = connect(Instant::now() + Duration::from_secs(5));
    let write = stream.try_clone().expect("clone");
    let mut b = nle_protocol::Client::new(BufReader::new(stream), write);
    assert_eq!(b.show().expect("show").revision, after);
    let applied = b
        .apply(
            after,
            vec![nle_core::Action::Split { track: 0, at: 0.5 }],
            None,
        )
        .expect("split from the second connection");
    assert_eq!(applied.revision, after + 1);
    assert_eq!(a.show().expect("show").revision, after + 1);

    // A second server on the same project refuses before binding.
    let second = spawn();
    let output = second.wait_with_output().expect("second server");
    assert!(!output.status.success(), "{output:?}");
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("already serving"),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Killing the owner leaves its socket/lock behind; the next server
    // recognizes the dead owner, clears both and binds.
    drop(a);
    drop(b);
    first.kill();
    assert!(socket.exists(), "a killed server leaves a stale socket");

    let mut third = ChildGuard::new(spawn());
    let _stream = connect(Instant::now() + Duration::from_secs(5));
    third.kill();
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_file(nle_core::state::session_lock_path(&sandbox.file(P)));
}

// A peer that stops draining stdout must not wedge the stdio server on the
// blocking writer queue: the reply path reports a full queue and the process
// exits cleanly instead of waiting on a join it can never satisfy.
#[test]
fn stdio_backpressure_does_not_wedge_the_loop() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve --stdio");
    let mut stdin = child.stdin.take().expect("piped stdin");
    let stdout = child.stdout.take().expect("piped stdout");
    // Write far more than the 256-slot writer queue + pipe buffer, and never
    // read the replies. The writer thread may block; the serve loop must not.
    std::thread::spawn(move || {
        for id in 0..2000u64 {
            let request = format!("{{\"jsonrpc\":\"2.0\",\"id\":{id},\"method\":\"hello\"}}\n");
            if stdin.write_all(request.as_bytes()).is_err() || stdin.flush().is_err() {
                return;
            }
        }
        // Keep the pipe open so the server never sees EOF and exits idle.
        std::thread::sleep(Duration::from_secs(30));
    });

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    // Keep stdout open (above) until the verdict so the writer cannot just
    // see EPIPE; that is the wedge this test is about.
    drop(stdout);
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    let status = status.expect("serve must not wedge on output backpressure");
    assert!(
        status.success(),
        "a peer that stops reading ends the stdio server cleanly: {status:?}"
    );
}

/// The stdio transport has no `set_read_timeout`, but it must enforce the same
/// partial-frame policy as a socket: bytes with no newline end the process,
/// not an idle wait. The outer bound is generous because the real deadline is 5 s.
#[test]
fn stdio_partial_frame_cannot_wedge() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve", "--stdio"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve --stdio");
    let mut stdin = child.stdin.take().expect("piped stdin");
    // Bytes, no newline. Keep the pipe open so only the deadline can end it.
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1")
        .expect("write a partial frame");
    stdin.flush().expect("flush");

    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    if status.is_none() {
        let _ = child.kill();
        let _ = child.wait();
    }
    drop(stdin);
    let status = status.expect("serve must not wedge on a partial frame");
    assert!(
        status.success(),
        "a partial frame ends the stdio server cleanly: {status:?}"
    );
}

// The socket transport's partial-frame deadline is wired by
// `set_read_timeout(FRAME_POLL)` + `FrameDeadline`; a peer that sends bytes
// with no newline must lose its connection, not wedge it forever. The server
// must still accept a fresh client afterwards.
#[cfg(unix)]
#[test]
fn socket_partial_frame_cannot_wedge() {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::{Duration, Instant};

    struct KillOnDrop(std::process::Child);
    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    let sandbox = Sandbox::new();
    sandbox.base();
    let server = KillOnDrop(common::spawn_socket_server(&sandbox, &[]));
    let socket = nle_core::state::session_socket_path(&sandbox.file(P));

    let mut stream = UnixStream::connect(&socket).expect("connect");
    stream
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1")
        .expect("write a partial frame");
    stream.flush().expect("flush");
    stream
        .set_read_timeout(Some(Duration::from_secs(1)))
        .expect("read timeout");

    let deadline = Instant::now() + Duration::from_secs(15);
    let mut buf = [0u8; 64];
    let closed = loop {
        match stream.read(&mut buf) {
            Ok(0) => break true,
            Ok(_) => {}
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break true,
        }
        if Instant::now() >= deadline {
            break false;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    assert!(closed, "a partial frame must close its connection");

    let mut second = UnixStream::connect(&socket).expect("second connection");
    second
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"method\":\"hello\",\"params\":null}\n")
        .expect("write hello");
    second.flush().expect("flush");
    second
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("read timeout");
    let mut reply = Vec::new();
    let mut chunk = [0u8; 256];
    loop {
        match second.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                reply.extend_from_slice(&chunk[..n]);
                if reply.contains(&b'\n') {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                break;
            }
            Err(_) => break,
        }
    }
    let text = String::from_utf8_lossy(&reply);
    assert!(
        text.contains("\"result\""),
        "the server still answers hello: {text}"
    );

    drop(server);
    let _ = std::fs::remove_file(&socket);
    let _ = std::fs::remove_file(nle_core::state::session_lock_path(&sandbox.file(P)));
}

#[test]
fn playhead_set_moves_the_shared_cursor() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let reply = call(&mut serve, 2, "playhead.set", Some(json!({"at": "3/2"})));
    assert_eq!(reply["result"]["at"], "3/2");
    assert_eq!(reply["result"]["revision"], revision);
    assert_eq!(reply["result"]["depth"], 0);
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "3/2");
    let show = call(&mut serve, 3, "project.show", None);
    assert_eq!(active(&show["result"])["playhead"], "3/2");

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn edl_track_is_zero_based() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let ok = call(&mut serve, 1, "timeline.edl", Some(json!({"track": 0})));
    let edl = ok["result"].as_str().expect("track EDL");
    assert!(edl.starts_with("edl://"), "{edl}");

    let bad = call(&mut serve, 2, "timeline.edl", Some(json!({"track": 99})));
    assert_eq!(bad["error"]["code"], -32602);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn action_apply_accepts_undo_as_an_alias() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let applied = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}],
            "from": "1/2"
        })),
    );
    let after = applied["result"]["revision"].as_u64().expect("revision");
    let _ = serve.read(); // project.changed

    // `from` is ignored for undo: the history restores the split's anchor.
    let undone = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": after,
            "actions": [{"action": "undo"}],
            "from": "3/1"
        })),
    );
    assert_eq!(undone["result"]["revision"], after + 1);
    assert_eq!(undone["result"]["playhead"], "1/2");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "1/2");

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn yank_and_paste_share_the_register_across_the_server() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");

    let yanked = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "yank", "track": 0, "target": {"clip": 1}}]
        })),
    );
    assert_eq!(
        yanked["result"]["revision"], revision,
        "a yank is not a model change"
    );
    assert_eq!(yanked["result"]["changed"], false);

    let pasted = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "paste", "track": 0, "at": 6.0, "ripple": false}]
        })),
    );
    assert_eq!(pasted["result"]["revision"], revision + 1);
    assert_eq!(pasted["result"]["changed"], true);
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");

    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        4
    );

    assert!(serve.finish().success(), "serve exits cleanly");

    // The server saved the register; the CLI can paste another copy.
    sandbox.ok(&["paste", "--at", "8"]);
    let project: Value =
        serde_json::from_str(&sandbox.ok(&["show", "--json"])).expect("project JSON");
    assert_eq!(
        active(&project)["timeline"]["tracks"][0]["segments"]
            .as_array()
            .expect("segments")
            .len(),
        5
    );
}

#[test]
fn nothing_to_undo_is_an_invalid_request_and_serving_continues() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let undone = call(
        &mut serve,
        2,
        "undo",
        Some(json!({"base_revision": revision})),
    );
    assert_eq!(undone["error"]["code"], -32600);

    let after = call(&mut serve, 3, "hello", None);
    assert_eq!(after["result"]["revision"], revision);

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[test]
fn serve_reanchors_the_playhead_like_the_tui() {
    let sandbox = Sandbox::new();
    sandbox.hostile_base();
    let mut serve = sandbox.serve();

    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let show = call(&mut serve, 2, "project.show", None);
    assert_eq!(active(&show["result"])["playhead"], "3/2");

    // The clip's out-edge moves before the playhead; the shared media anchor
    // resolves to the new out-edge (1 s), just as the TUI would.
    let trimmed = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "trim_out", "track": 0, "at": 1.0, "ripple": false}],
            "from": "3/2"
        })),
    );
    assert_eq!(trimmed["result"]["changed"], true);
    assert_eq!(trimmed["result"]["playhead"], "1/1");
    let event = serve.read();
    assert_eq!(event["method"], "project.changed");
    let event = serve.read();
    assert_eq!(event["method"], "playhead");
    assert_eq!(event["params"]["at"], "1/1");

    let show = call(&mut serve, 4, "project.show", None);
    assert_eq!(active(&show["result"])["playhead"], "1/1");
    assert!(serve.finish().success(), "serve exits cleanly");
}
