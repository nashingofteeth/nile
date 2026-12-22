//! The server beside a foreign writer: the `--stdio` session lock and the
//! reload that makes a stale CLI/server edit a CAS conflict instead of a
//! silent overwrite.

mod common;

use common::rpc::{active, call};
use common::{P, Sandbox};
use serde_json::{Value, json};

/// Send one request and discard the event notifications queued by the
/// preceding mutation until this id's reply arrives.
fn call_past_events(
    serve: &mut common::Serve,
    id: u64,
    method: &str,
    params: Option<Value>,
) -> Value {
    let mut request = json!({"jsonrpc": "2.0", "id": id, "method": method});
    if let Some(params) = params {
        request["params"] = params;
    }
    serve.send(&request);
    loop {
        let reply = serve.read();
        if reply["id"] == id {
            return reply;
        }
    }
}

// `--stdio` is a real session, not an unguarded pipe: a second one on the
// same project must refuse before it recovers jobs or writes anything.
#[test]
fn stdio_server_takes_the_session_lock() {
    use std::process::{Command, Stdio};

    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut first = sandbox.serve();
    let hello = call(&mut first, 1, "hello", None);
    assert!(hello["result"]["revision"].is_u64(), "{hello}");

    let second = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve", "--stdio"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn the second stdio server");
    assert!(!second.status.success(), "{second:?}");
    let stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        stderr.contains("a server is already editing"),
        "the lock names the live owner: {stderr}"
    );

    drop(first);
}

// The opt-out is explicit: a harness that owns the directory can run two
// pipes, but it cannot do so by accident.
#[test]
fn stdio_no_lock_allows_a_second_server() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};

    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut first = sandbox.serve();
    let _ = call(&mut first, 1, "hello", None);

    let mut second = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(sandbox.path())
        .args(["--project", P, "serve", "--stdio", "--no-lock"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn the unlocked stdio server");
    let mut stdin = second.stdin.take().expect("piped stdin");
    let mut stdout = BufReader::new(second.stdout.take().expect("piped stdout"));
    writeln!(
        stdin,
        "{}",
        json!({"jsonrpc": "2.0", "id": 1, "method": "hello"})
    )
    .expect("write hello");
    stdin.flush().expect("flush hello");
    let mut line = String::new();
    stdout.read_line(&mut line).expect("read the reply");
    let reply: Value = serde_json::from_str(&line).expect("JSON reply");
    assert!(reply["result"]["revision"].is_u64(), "{reply}");

    drop(stdin);
    let _ = second.wait();
    drop(first);
}

// A CLI edit beside a live stdio server is a foreign write. The server
// adopts it before the next call, so the old base_revision conflicts instead
// of overwriting it, and a retry builds on the CLI's project.
#[test]
fn a_foreign_cli_write_is_adopted_not_overwritten() {
    let sandbox = Sandbox::new();
    sandbox.ok(&["init"]);
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let stale = hello["result"]["revision"].as_u64().expect("revision");
    let depth = hello["result"]["depth"].as_u64().expect("depth");

    // One-shot CLI edit: adds an audio track and saves project and sidecar.
    sandbox.ok(&["track", "add", "audio"]);

    let refused = call(
        &mut serve,
        2,
        "action.apply",
        Some(json!({
            "base_revision": stale,
            "actions": [{"action": "track_add", "kind": "Video"}]
        })),
    );
    assert_eq!(refused["error"]["code"], -32001, "{refused}");
    assert_eq!(refused["error"]["data"]["expected"], stale);
    assert_eq!(refused["error"]["data"]["actual"], stale + 1);

    // The server reloaded the CLI's project: the audio track is there.
    let show = call_past_events(&mut serve, 3, "project.show", None);
    let tracks = active(&show["result"])["timeline"]["tracks"]
        .as_array()
        .expect("tracks");
    assert_eq!(tracks.len(), 2, "the CLI's audio track survived");
    assert_eq!(tracks[1]["kind"], "Audio");

    let hello = call(&mut serve, 4, "hello", None);
    let fresh = hello["result"]["revision"].as_u64().expect("new revision");
    assert_eq!(
        hello["result"]["depth"],
        depth + 1,
        "the CLI edit joined history"
    );

    // A retry at the fresh revision succeeds; its undo removes only the
    // server's edit, leaving the CLI's track in place.
    let applied = call(
        &mut serve,
        5,
        "action.apply",
        Some(json!({
            "base_revision": fresh,
            "actions": [{"action": "track_add", "kind": "Video"}]
        })),
    );
    assert_eq!(applied["result"]["changed"], true);
    let after = applied["result"]["revision"].as_u64().expect("revision");
    let show = call_past_events(&mut serve, 6, "project.show", None);
    assert_eq!(
        active(&show["result"])["timeline"]["tracks"]
            .as_array()
            .expect("tracks")
            .len(),
        3
    );

    let undone = call(&mut serve, 7, "undo", Some(json!({"base_revision": after})));
    assert_eq!(undone["result"]["changed"], true);
    let show = call_past_events(&mut serve, 8, "project.show", None);
    let tracks = active(&show["result"])["timeline"]["tracks"]
        .as_array()
        .expect("tracks");
    assert_eq!(tracks.len(), 2, "undo removed only the server's track");
    assert_eq!(tracks[1]["kind"], "Audio", "the CLI's track is untouched");
    assert!(serve.finish().success(), "serve exits cleanly");
}

// A deleted project is a foreign change: reads keep the in-memory snapshot
// serving, but a mutation must refuse instead of recreating the file.
#[test]
fn a_mutation_after_the_project_file_disappears_is_refused() {
    let sandbox = Sandbox::new();
    sandbox.base();
    let mut serve = sandbox.serve();
    let hello = call(&mut serve, 1, "hello", None);
    let revision = hello["result"]["revision"].as_u64().expect("revision");
    let path = sandbox.file(P);
    std::fs::remove_file(&path).expect("remove the project file");

    let show = call_past_events(&mut serve, 2, "project.show", None);
    assert_eq!(show["result"]["revision"], revision, "reads still serve");

    let refused = call(
        &mut serve,
        3,
        "action.apply",
        Some(json!({
            "base_revision": revision,
            "actions": [{"action": "split", "track": 0, "at": 1.0}]
        })),
    );
    assert_eq!(refused["error"]["code"], -32603, "{refused}");
    assert!(
        !path.exists(),
        "the refused mutation recreated the removed project file"
    );

    let playhead = call(&mut serve, 4, "playhead.set", Some(json!({"at": "1/1"})));
    assert_eq!(playhead["error"]["code"], -32603, "{playhead}");
    assert!(
        !path.exists(),
        "a refused playhead update recreated the file"
    );
    assert!(serve.finish().success(), "serve exits cleanly");
}
