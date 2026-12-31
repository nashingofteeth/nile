//! `nile mcp` over scripted stdio: MCP lifecycle, every tool, the shared
//! edit seam, sequence scope, passive job reads, explicit CAS overrides and
//! the lock. No media is probed: two synthetic sequences are enough to prove
//! edits persist and land on the active one.

use nle_store::prelude::*;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

use nle_core::jobs::{JobExport, JobState};
use nle_core::timeline::Segment;
use nle_core::{Clip, Project, Seconds, TrackKind, VideoSettings};
use nle_store::JobStore;
use serde_json::{Value, json};

/// Two sequences with one 4 s clip each (`clip.mp4`), at 30 fps, and no
/// media file: split/switch only need the model.
fn seed_project(dir: &Path) -> PathBuf {
    let path = dir.join("p.json");
    let mut project = Project::new();
    project.fps = Some(Seconds::from_integer(30));
    project.video = Some(VideoSettings {
        width: 1280,
        height: 720,
    });
    let probe = nle_core::testing::Probe::new()
        .size(1280, 720)
        .duration("4.0")
        .format("mov,mp4")
        .build();
    let (asset, new) = project
        .add_asset(PathBuf::from("clip.mp4"), probe)
        .expect("pool the clip");
    assert!(new, "the fixture starts with an empty pool");
    let clip = |id: u32| {
        Segment::Clip(Clip::new(
            id,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(4),
        ))
    };
    let track = project
        .timeline
        .tracks
        .first_mut()
        .expect("the default video track");
    assert_eq!(track.kind, TrackKind::Video);
    track.segments.push(clip(1));
    let second = project
        .add_sequence(
            "Vertical",
            Some(Seconds::from_integer(30)),
            Some(VideoSettings {
                width: 1080,
                height: 1920,
            }),
        )
        .expect("add the second sequence");
    let second = project.sequence_mut(second).expect("the second sequence");
    second.timeline.tracks[0].segments.push(clip(1));
    project.save(&path).expect("save the fixture");
    path
}

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    fn spawn(project: &Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_nile"))
            .current_dir(project.parent().expect("project parent"))
            .arg("--project")
            .arg(project)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn nile mcp");
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        Self {
            child,
            stdin: Some(stdin),
            stdout: BufReader::new(stdout),
        }
    }

    fn send(&mut self, value: &Value) {
        self.send_raw(&value.to_string());
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin is open");
        writeln!(stdin, "{line}").expect("write request");
        stdin.flush().expect("flush request");
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read nile mcp");
        assert!(n > 0, "nile mcp closed stdout");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("non-JSON stdout {line:?}: {e}"))
    }

    fn request(&mut self, value: Value) -> Value {
        self.send(&value);
        self.read()
    }

    fn finish(mut self) -> std::process::ExitStatus {
        drop(self.stdin.take());
        self.child.wait().expect("wait for nile mcp")
    }
}

fn tool_text(response: &Value) -> Value {
    assert!(
        response.get("error").is_none(),
        "unexpected JSON-RPC error: {response}"
    );
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("tool result has no text content: {response}"));
    serde_json::from_str(text).unwrap_or_else(|e| panic!("tool text is not JSON {text:?}: {e}"))
}

fn tool_call(id: u64, name: &str, arguments: Option<Value>) -> Value {
    let mut params = json!({"name": name});
    if let Some(arguments) = arguments {
        params["arguments"] = arguments;
    }
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params})
}

fn sequence(project: &Value, id: u64) -> &Value {
    project["sequences"]
        .as_array()
        .expect("sequences")
        .iter()
        .find(|sequence| sequence["id"] == id)
        .unwrap_or_else(|| panic!("sequence #{id} in {project}"))
}

#[test]
fn mcp_round_trip_tools_edit_and_errors() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project_path = seed_project(dir.path());
    let mut mcp = Mcp::spawn(&project_path);

    let initialize = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2024-11-05",
            "capabilities": {},
            "clientInfo": {"name": "scripted-test", "version": "0"}
        }
    }));
    assert_eq!(initialize["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(
        initialize["result"]["capabilities"]["tools"]["listChanged"],
        false
    );
    // A notification gets no response, even without a `jsonrpc` marker; the
    // next request still matches.
    mcp.send_raw(r#"{"method":"notifications/initialized"}"#);

    let listed = mcp.request(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("tool name"))
        .collect();
    assert_eq!(
        names,
        [
            "project_show",
            "sequence_list",
            "sequence_use",
            "action_preview",
            "action_apply",
            "annotation_list",
            "history_list",
            "job_list",
            "job_get",
        ]
    );

    let ping = mcp.request(json!({"jsonrpc": "2.0", "id": 3, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));

    let show = mcp.request(tool_call(4, "project_show", None));
    assert_eq!(show["result"]["isError"], false);
    let project = tool_text(&show);
    assert_eq!(project["revision"], 0);
    assert_eq!(
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    // Preview writes nothing: same revision, one clip.
    let preview = mcp.request(tool_call(
        5,
        "action_preview",
        Some(json!({"actions": [{"action": "split", "track": 0, "at": 2.0}]})),
    ));
    let preview = tool_text(&preview);
    assert_eq!(preview["changed"], true);
    assert_eq!(preview["revision"], 0);
    assert!(preview["diff"].is_object(), "{preview}");

    // Apply the split through the shared serve seam; the adapter learns the
    // new revision from the outcome.
    let applied = mcp.request(tool_call(
        6,
        "action_apply",
        Some(json!({"actions": [{"action": "split", "track": 0, "at": 2.0}]})),
    ));
    let applied = tool_text(&applied);
    assert_eq!(applied["changed"], true);
    assert_eq!(applied["revision"], 1);

    let show = mcp.request(tool_call(7, "project_show", None));
    let project = tool_text(&show);
    assert_eq!(project["revision"], 1);
    assert_eq!(
        project["sequences"][0]["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        2
    );

    // The remaining read tools address the same session.
    let sequences = tool_text(&mcp.request(tool_call(8, "sequence_list", None)));
    assert_eq!(sequences["active"], 1);
    assert_eq!(sequences["sequences"][0]["clips"], 2);
    assert_eq!(sequences["sequences"][1]["clips"], 1);

    // Switch the edit scope; the revision is session state and does not move.
    let used = tool_text(&mcp.request(tool_call(9, "sequence_use", Some(json!({"id": 2})))));
    assert_eq!(used["active"], 2);
    assert_eq!(used["revision"], 1);
    let sequences = tool_text(&mcp.request(tool_call(10, "sequence_list", None)));
    assert_eq!(sequences["active"], 2);

    // The next edit lands on the newly active sequence.
    let applied = mcp.request(tool_call(
        11,
        "action_apply",
        Some(json!({"actions": [{"action": "split", "track": 0, "at": 1.0}]})),
    ));
    let applied = tool_text(&applied);
    assert_eq!(applied["changed"], true);
    assert_eq!(applied["revision"], 2);
    let show = tool_text(&mcp.request(tool_call(12, "project_show", None)));
    assert_eq!(show["active"], 2);
    assert_eq!(show["revision"], 2);
    assert_eq!(
        sequence(&show, 1)["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "the first sequence is untouched"
    );
    assert_eq!(
        sequence(&show, 2)["timeline"]["tracks"][0]["segments"]
            .as_array()
            .unwrap()
            .len(),
        2,
        "the split landed on the active sequence"
    );

    let annotations = tool_text(&mcp.request(tool_call(13, "annotation_list", None)));
    assert_eq!(annotations["sequence"], 2);
    assert_eq!(annotations["annotations"], json!([]));

    let jobs = tool_text(&mcp.request(tool_call(14, "job_list", None)));
    assert_eq!(jobs["revision"], 2);
    assert_eq!(jobs["jobs"], json!([]));

    // A missing job is a tool failure, not a transport failure.
    let missing = mcp.request(tool_call(15, "job_get", Some(json!({"id": 999}))));
    assert_eq!(missing["result"]["isError"], true);
    let body = tool_text(&missing);
    assert!(body["error"].is_object(), "{body}");

    // history_list reads one sequence's stack; absent means the active one.
    let history = tool_text(&mcp.request(tool_call(21, "history_list", None)));
    assert_eq!(history["sequence"], 2);
    assert_eq!(history["depth"], 1);
    assert_eq!(history["entries"][0]["state"], "done");
    assert!(
        history["entries"][0]["desc"]
            .as_str()
            .is_some_and(|desc| desc.contains("split")),
        "{history}"
    );
    let first =
        tool_text(&mcp.request(tool_call(22, "history_list", Some(json!({"sequence": 1})))));
    assert_eq!(first["sequence"], 1);
    assert_eq!(first["depth"], 1);

    // An unknown sequence is a tool failure, not an empty log.
    let unknown = mcp.request(tool_call(
        23,
        "history_list",
        Some(json!({"sequence": 999})),
    ));
    assert_eq!(unknown["result"]["isError"], true);
    let body = tool_text(&unknown);
    assert_eq!(body["error"]["code"], -32602);
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("sequence #999")),
        "{body}"
    );

    // An explicit stale CAS token is a tool error with the conflict data.
    // The adapter's tracked token is already current (every reply advances
    // it), so the same edit succeeds afterwards without an override.
    let stale = mcp.request(tool_call(
        16,
        "action_apply",
        Some(json!({
            "actions": [{"action": "split", "track": 0, "at": 3.0}],
            "base_revision": 0
        })),
    ));
    assert_eq!(stale["result"]["isError"], true);
    let body = tool_text(&stale);
    assert_eq!(body["error"]["code"], -32001);
    assert_eq!(body["error"]["data"]["expected"], 0);
    assert_eq!(body["error"]["data"]["actual"], 2);
    assert!(
        body["hint"]
            .as_str()
            .is_some_and(|h| h.contains("project_show"))
    );

    let retried = mcp.request(tool_call(
        17,
        "action_apply",
        Some(json!({"actions": [{"action": "split", "track": 0, "at": 3.0}]})),
    ));
    let retried = tool_text(&retried);
    assert_eq!(retried["revision"], 3);
    assert_eq!(retried["changed"], true);

    // Unknown tool and method are protocol errors; malformed JSON is a
    // parse error with a null id.
    let unknown_tool = mcp.request(tool_call(18, "not_a_tool", None));
    assert_eq!(unknown_tool["error"]["code"], -32602);

    let unknown_method = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 19,
        "method": "tools/nope"
    }));
    assert_eq!(unknown_method["error"]["code"], -32601);

    mcp.send_raw("{\"jsonrpc\":\"2.0\",\"id\":20,");
    let parse = mcp.read();
    assert_eq!(parse["id"], Value::Null);
    assert_eq!(parse["error"]["code"], -32700);

    // The session owns the lock while it runs, under owner `mcp`.
    let lock = std::fs::read_to_string(nle_store::state::session_lock_path(&project_path))
        .expect("serve.lock exists while mcp runs");
    assert_eq!(lock.lines().nth(1), Some("mcp"), "lock owner: {lock:?}");

    let status = mcp.finish();
    assert!(status.success(), "nile mcp exited: {status:?}");

    // The edits reached the project file, not just the handler's memory, and
    // the history names this front-end as the actor.
    let saved = Project::load(&project_path).expect("reload the project");
    assert_eq!(saved.revision, 3);
    assert_eq!(saved.timeline.tracks[0].segments.len(), 3);
    assert_eq!(
        saved.sequence(1).unwrap().timeline.tracks[0].segments.len(),
        2
    );
    let history = std::fs::read_to_string(nle_store::state::history_path(&project_path))
        .expect("history sidecar");
    assert!(
        history.contains("nile-mcp-editor"),
        "writer actor provenance: {history}"
    );
    assert!(
        !history.contains("\"nile-mcp\""),
        "writer actor must not use the read-only bridge name: {history}"
    );
}

#[test]
fn mcp_reads_queued_jobs_without_dispatching() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project_path = seed_project(dir.path());
    let project = Project::load(&project_path).expect("load the fixture");
    let output = dir.path().join("queued.mp4");
    let store = JobStore::at(&project_path);
    let job = store
        .create(&project, 1, output.clone(), JobExport::default())
        .expect("seed a queued job");
    let running_output = dir.path().join("running.mp4");
    let mut running = store
        .create(&project, 1, running_output.clone(), JobExport::default())
        .expect("seed a running job");
    running.state = JobState::Running;
    store.update(&running).expect("mark running");

    let mut mcp = Mcp::spawn(&project_path);
    let listed = tool_text(&mcp.request(tool_call(1, "job_list", None)));
    assert_eq!(listed["jobs"][0]["state"], "queued");
    assert_eq!(listed["jobs"][1]["state"], "running");
    let got = tool_text(&mcp.request(tool_call(2, "job_get", Some(json!({"id": job.id})))));
    assert_eq!(got["state"], "queued");
    let got = tool_text(&mcp.request(tool_call(3, "job_get", Some(json!({"id": running.id})))));
    assert_eq!(got["state"], "running", "MCP must not recover it");

    // A dispatching queue would pick the queued job up promptly; an MCP
    // observer must leave both records and create no deliverable.
    std::thread::sleep(std::time::Duration::from_millis(150));
    let listed = tool_text(&mcp.request(tool_call(4, "job_list", None)));
    assert_eq!(listed["jobs"][0]["state"], "queued");
    assert_eq!(listed["jobs"][1]["state"], "running");
    assert!(!output.exists(), "MCP must not render the queued job");
    assert!(
        !running_output.exists(),
        "MCP must not render the running job"
    );

    assert!(mcp.finish().success());
}

#[test]
fn mcp_partial_frame_cannot_wedge() {
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().expect("tempdir");
    let project_path = seed_project(dir.path());
    let mut mcp = Mcp::spawn(&project_path);
    let stdin = mcp.stdin.as_mut().expect("stdin is open");
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1")
        .expect("write partial frame");
    stdin.flush().expect("flush partial frame");
    // Keep stdin open: only the partial-frame deadline can end the process.
    let deadline = Instant::now() + Duration::from_secs(15);
    let status = loop {
        if let Some(status) = mcp.child.try_wait().expect("try_wait") {
            break Some(status);
        }
        if Instant::now() >= deadline {
            break None;
        }
        std::thread::sleep(Duration::from_millis(25));
    };
    if status.is_none() {
        let _ = mcp.child.kill();
        let _ = mcp.child.wait();
    }
    let status = status.expect("nile mcp must not wedge on a partial frame");
    assert!(
        !status.success(),
        "a partial frame is reported instead of hanging: {status:?}"
    );
}

#[cfg(unix)]
#[test]
fn a_second_session_refuses_while_mcp_owns_the_project() {
    let dir = tempfile::tempdir().expect("tempdir");
    let project_path = seed_project(dir.path());
    let mut mcp = Mcp::spawn(&project_path);
    let ping = mcp.request(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert!(ping.get("result").is_some(), "{ping}");

    // Socket `serve` binds the lock before building a handler, so it refuses
    // with the owner's message. (`--stdio` is deliberately lock-free for
    // pipes; `nile mcp` is the mode that owns the lock on its own.)
    let refused = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(dir.path())
        .arg("--project")
        .arg(&project_path)
        .arg("serve")
        .output()
        .expect("spawn a second session");
    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("an MCP session is already editing"),
        "second session should name the mcp owner:\n{stderr}"
    );

    assert!(mcp.finish().success());
    assert!(
        !nle_store::state::session_lock_path(&project_path).exists(),
        "the lock is removed when mcp exits"
    );
}
