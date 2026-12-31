//! Real-server integration for `nile-mcp`: attach to `nile serve`'s socket,
//! keep its lock/ownership untouched, expose the read-only review/perception
//! tools and map server refusals to MCP tool errors.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use nle_core::IntentScope;
use nle_protocol::{Call, Client, Reply};
use serde_json::{Value, json};

/// Prefer a short temp root: macOS's long default TMPDIR pushes
/// `.nile/project-nile.json/session.sock` past `sun_path` (104 bytes), so
/// socket-mode tests would fail to bind on `/private/var/folders/...`.
fn tempdir() -> tempfile::TempDir {
    let short = Path::new("/tmp");
    if short.is_dir()
        && let Ok(dir) = tempfile::Builder::new()
            .prefix("nile-mcp-")
            .tempdir_in(short)
    {
        return dir;
    }
    tempfile::tempdir().expect("temp dir")
}

fn build_nile_if_missing() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(bin) = std::env::var_os("NILE_BIN") {
            return PathBuf::from(bin);
        }
        let sibling = Path::new(env!("CARGO_BIN_EXE_nile-mcp"))
            .parent()
            .expect("test binary has a parent")
            .join("nile");
        if sibling.is_file() {
            return sibling;
        }
        // Package-level tests stay self-contained: build the workspace `nile`
        // binary when only this package was built, then use Cargo's reported
        // artifact path (or the sibling in the common same-target case).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(&workspace)
            .args([
                "build",
                "--locked",
                "-p",
                "nile",
                "--bin",
                "nile",
                "--message-format=json",
            ])
            .output()
            .expect("run cargo build -p nile");
        assert!(
            output.status.success(),
            "building the workspace nile binary for package tests failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let artifact = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| {
                message["reason"] == "compiler-artifact" && message["target"]["name"] == "nile"
            })
            .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
            .next_back();
        if let Some(path) = artifact
            && path.is_file()
        {
            return path;
        }
        assert!(
            sibling.is_file(),
            "package tests could not locate the built nile binary ({}); set NILE_BIN",
            sibling.display()
        );
        sibling
    })
    .clone()
}
fn nile_bin() -> PathBuf {
    build_nile_if_missing()
}

fn run_nile_out(dir: &Path, project: &Path, args: &[&str]) -> String {
    let out = Command::new(nile_bin())
        .current_dir(dir)
        .arg("--project")
        .arg(project)
        .args(args)
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "nile {args:?} failed:\n{}\n{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn run_nile(dir: &Path, project: &Path, args: &[&str]) {
    let _ = run_nile_out(dir, project, args);
}

fn run_ffmpeg(dir: &Path, args: &[&str]) {
    let out = Command::new("ffmpeg")
        .current_dir(dir)
        .args(["-v", "error", "-y"])
        .args(args)
        .output()
        .expect("spawn ffmpeg");
    assert!(
        out.status.success(),
        "ffmpeg {args:?} failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn wait_for_socket(project: &Path, server: &mut Child) -> UnixStream {
    let socket = nle_store::state::session_socket_path(project);
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = UnixStream::connect(&socket) {
            return stream;
        }
        if let Some(status) = server.try_wait().expect("check server") {
            panic!("nile serve exited early with {status:?}");
        }
        if Instant::now() >= deadline {
            panic!("nile serve did not open {}", socket.display());
        }
        std::thread::sleep(Duration::from_millis(25));
    }
}

fn spawn_server(dir: &Path, project: &Path) -> Child {
    let mut server = Command::new(nile_bin())
        .current_dir(dir)
        .arg("--project")
        .arg(project)
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve");
    let stream = wait_for_socket(project, &mut server);
    drop(stream);
    server
}

fn signal(pid: u32, name: &str) {
    let status = Command::new("kill")
        .args([name, &pid.to_string()])
        .status()
        .expect("send signal");
    assert!(status.success(), "send {name} to nile serve");
}

fn hello(project: &Path) -> nle_protocol::Hello {
    let stream = UnixStream::connect(nle_store::state::session_socket_path(project))
        .expect("connect to nile serve");
    let reader = stream.try_clone().expect("clone socket");
    let mut client = Client::new(BufReader::new(reader), stream);
    client.hello().expect("hello")
}

struct Mcp {
    child: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
}

impl Mcp {
    fn spawn(dir: &Path, project: &Path) -> Self {
        Self::spawn_with_timeouts(dir, project, None, None)
    }

    fn spawn_with_timeouts(
        dir: &Path,
        project: &Path,
        read_ms: Option<u64>,
        write_ms: Option<u64>,
    ) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_nile-mcp"));
        command
            .current_dir(dir)
            .arg("--project")
            .arg(project)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        if let Some(read_ms) = read_ms {
            command.env("NILE_MCP_READ_TIMEOUT_MS", read_ms.to_string());
        }
        if let Some(write_ms) = write_ms {
            command.env("NILE_MCP_WRITE_TIMEOUT_MS", write_ms.to_string());
        }
        let mut child = command.spawn().expect("spawn nile-mcp");
        Self {
            stdin: child.stdin.take(),
            stdout: BufReader::new(child.stdout.take().expect("piped stdout")),
            child,
        }
    }

    fn send_raw(&mut self, line: &str) {
        let stdin = self.stdin.as_mut().expect("stdin");
        writeln!(stdin, "{line}").expect("write");
        stdin.flush().expect("flush");
    }

    fn read(&mut self) -> Value {
        let mut line = String::new();
        let n = self.stdout.read_line(&mut line).expect("read nile-mcp");
        assert!(n > 0, "nile-mcp closed stdout");
        serde_json::from_str(&line).unwrap_or_else(|e| panic!("non-JSON {line:?}: {e}"))
    }

    fn request(&mut self, value: Value) -> Value {
        self.send_raw(&value.to_string());
        self.read()
    }

    fn finish(mut self) -> std::process::ExitStatus {
        drop(self.stdin.take());
        self.child.wait().expect("wait nile-mcp")
    }
}

fn tool_call(id: u64, name: &str, arguments: Option<Value>) -> Value {
    let mut params = json!({"name": name});
    if let Some(arguments) = arguments {
        params["arguments"] = arguments;
    }
    json!({"jsonrpc": "2.0", "id": id, "method": "tools/call", "params": params})
}

fn tool_result(response: &Value) -> (bool, Value) {
    assert!(response.get("error").is_none(), "{response}");
    let is_error = response["result"]["isError"]
        .as_bool()
        .expect("isError bool");
    let text = response["result"]["content"][0]["text"]
        .as_str()
        .expect("tool text");
    let body: Value = serde_json::from_str(text).expect("tool JSON text");
    (is_error, body)
}

#[test]
fn nile_mcp_attaches_read_only_and_exposes_the_review_model() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_nile(dir.path(), &project, &["init", "--force"]);
    run_nile(
        dir.path(),
        &project,
        &[
            "sequence", "add", "Review", "--fps", "30", "--width", "1280", "--height", "720",
        ],
    );
    run_nile(dir.path(), &project, &["sequence", "use", "2"]);

    let mut server = Command::new(nile_bin())
        .current_dir(dir.path())
        .arg("--project")
        .arg(&project)
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve");
    let stream = wait_for_socket(&project, &mut server);
    drop(stream);

    // Propose one intent through the public protocol so the bridge has a
    // proposal and evidence bundle to inspect.
    let socket = UnixStream::connect(nle_store::state::session_socket_path(&project))
        .expect("connect to nile serve");
    let reader = socket.try_clone().expect("clone socket");
    let mut client = Client::new(BufReader::new(reader), socket);
    let before_hello = client.hello().expect("hello");
    let intent = match client
        .call(Call::IntentPropose {
            expert: "review-test".into(),
            expert_version: "0.1.0".into(),
            sequence: 2,
            title: "Review proposal".into(),
            brief: "Check the evidence bundle".into(),
            scope: IntentScope::default(),
            sequence_plan: None,
            payload: Value::Null,
            actions: Vec::new(),
            expectations: Vec::new(),
            alternate: None,
            artifacts: Vec::new(),
            base_revision: before_hello.revision,
        })
        .expect("propose intent")
    {
        Reply::Intent(intent) => intent,
        other => panic!("unexpected propose reply {other:?}"),
    };
    drop(client);

    let lock_path = nle_store::state::session_lock_path(&project);
    let before_project = std::fs::read(&project).expect("project bytes");
    let before_lock = std::fs::read_to_string(&lock_path).expect("serve lock");
    assert_eq!(before_lock.lines().nth(1), Some("serve"));

    let mut mcp = Mcp::spawn(dir.path(), &project);
    let initialize = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2024-11-05"}
    }));
    assert_eq!(initialize["result"]["protocolVersion"], "2024-11-05");
    assert_eq!(initialize["result"]["serverInfo"]["name"], "nile-mcp");
    mcp.send_raw(r#"{"method":"notifications/initialized"}"#);

    let listed = mcp.request(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}));
    let names: Vec<&str> = listed["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .map(|tool| tool["name"].as_str().expect("name"))
        .collect();
    assert_eq!(
        names,
        [
            "project_show",
            "sequence_list",
            "annotation_list",
            "history_list",
            "intent_list",
            "intent_get",
            "intent_preview",
            "look_sheet",
            "listen_transcript",
            "listen_levels",
            "expectation_catalog",
            "expectation_check",
        ]
    );

    let (is_error, project_json) = tool_result(&mcp.request(tool_call(3, "project_show", None)));
    assert!(!is_error);
    assert_eq!(project_json["active"], 2);
    assert_eq!(project_json["sequences"].as_array().map(Vec::len), Some(2));
    assert_eq!(project_json["revision"], before_hello.revision);

    let (is_error, sequences) = tool_result(&mcp.request(tool_call(4, "sequence_list", None)));
    assert!(!is_error);
    assert_eq!(sequences["active"], 2);
    assert_eq!(sequences["sequences"].as_array().map(Vec::len), Some(2));

    let (is_error, annotations) = tool_result(&mcp.request(tool_call(
        5,
        "annotation_list",
        Some(json!({"sequence": 2})),
    )));
    assert!(!is_error);
    assert_eq!(annotations["sequence"], 2);
    assert_eq!(annotations["annotations"], json!([]));

    let (is_error, history) =
        tool_result(&mcp.request(tool_call(6, "history_list", Some(json!({"sequence": 2})))));
    assert!(!is_error);
    assert_eq!(history["sequence"], 2);
    assert_eq!(history["depth"], 0);

    let (is_error, intents) = tool_result(&mcp.request(tool_call(7, "intent_list", None)));
    assert!(!is_error);
    let listed_intents = intents["intents"].as_array().expect("intents");
    assert_eq!(listed_intents.len(), 1);
    assert_eq!(listed_intents[0]["id"], intent.id);
    assert_eq!(listed_intents[0]["title"], "Review proposal");

    let (is_error, got) =
        tool_result(&mcp.request(tool_call(8, "intent_get", Some(json!({"id": intent.id})))));
    assert!(!is_error);
    assert_eq!(got["id"], intent.id);
    assert_eq!(got["expert"], "review-test");
    assert_eq!(got["brief"], "Check the evidence bundle");

    let (is_error, preview) = tool_result(&mcp.request(tool_call(
        9,
        "intent_preview",
        Some(json!({"id": intent.id})),
    )));
    assert!(!is_error, "{preview}");
    let evidence = preview["evidence"].as_object().expect("evidence bundle");
    assert_eq!(evidence["provenance"]["intent"], intent.id);
    assert_eq!(evidence["provenance"]["expert"], "review-test");
    assert!(evidence["diff"].is_object());
    assert!(evidence["expectations"].is_array());
    assert!(evidence["refs"].is_object());
    assert_eq!(
        preview["revision"], before_hello.revision,
        "preview is read-only"
    );

    let (is_error, catalog) = tool_result(&mcp.request(tool_call(10, "expectation_catalog", None)));
    assert!(!is_error);
    assert_eq!(catalog["version"], 1);
    let catalog_names: Vec<&str> = catalog["entries"]
        .as_array()
        .expect("catalog")
        .iter()
        .map(|entry| entry["name"].as_str().expect("name"))
        .collect();
    for required in [
        "clamp_invariants",
        "sync",
        "duration",
        "audio_levels",
        "cam",
    ] {
        assert!(catalog_names.contains(&required), "{catalog_names:?}");
    }

    let (is_error, duration) = tool_result(&mcp.request(tool_call(
        11,
        "expectation_check",
        Some(json!({
            "check": {"name": "duration", "min": "0/1", "max": "0/1"},
            "sequence": 2
        })),
    )));
    assert!(!is_error);
    assert_eq!(duration["name"], "duration");
    assert_eq!(duration["result"], "pass");

    // Server refusals are tool errors with the typed code/message preserved.
    for (id, name, arguments, code, needle) in [
        (
            12,
            "intent_get",
            Some(json!({"id": 9999})),
            -32602,
            "intent #9999",
        ),
        (
            13,
            "look_sheet",
            Some(json!({"sequence": 2, "cuts": true})),
            -32602,
            "timeline is empty",
        ),
        (
            14,
            "listen_transcript",
            Some(json!({"asset": 99})),
            -32602,
            "asset #99",
        ),
        (
            15,
            "listen_levels",
            Some(json!({"product": "not-a-product"})),
            -32602,
            "not a product hash",
        ),
    ] {
        let (is_error, body) = tool_result(&mcp.request(tool_call(id, name, arguments)));
        assert!(is_error, "{name}: {body}");
        assert_eq!(body["error"]["code"], code, "{name}: {body}");
        assert!(
            body["error"]["message"]
                .as_str()
                .is_some_and(|message| message.contains(needle)),
            "{name}: {body}"
        );
    }

    let unknown_tool = mcp.request(tool_call(16, "action_apply", None));
    assert_eq!(unknown_tool["error"]["code"], -32602);
    let unknown_method = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 17,
        "method": "tools/nope"
    }));
    assert_eq!(unknown_method["error"]["code"], -32601);

    // While the bridge runs, the server still owns serve.lock; after it exits
    // the lock is unchanged and the server keeps serving the project.
    let while_lock = std::fs::read_to_string(&lock_path).expect("serve lock");
    assert_eq!(while_lock, before_lock, "nile-mcp never touches serve.lock");
    let status = mcp.finish();
    assert!(status.success(), "nile-mcp exited: {status:?}");

    let after_lock = std::fs::read_to_string(&lock_path).expect("serve lock after mcp");
    assert_eq!(after_lock, before_lock);
    let after_hello = hello(&project);
    assert_eq!(after_hello.revision, before_hello.revision);
    assert_eq!(
        std::fs::read(&project).expect("project bytes after mcp"),
        before_project,
        "read-only tools never write the project file"
    );

    let _ = server.kill();
    let _ = server.wait();
}

#[test]
fn nile_mcp_without_a_server_names_the_fix() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_nile(dir.path(), &project, &["init", "--force"]);
    let out = Command::new(env!("CARGO_BIN_EXE_nile-mcp"))
        .current_dir(dir.path())
        .arg("--project")
        .arg(&project)
        .output()
        .expect("spawn nile-mcp");
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(
        stderr.contains("cannot reach a running nile server"),
        "{stderr}"
    );
    assert!(stderr.contains("nile serve"), "{stderr}");
}

#[test]
fn nile_mcp_serves_perception_tools() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_ffmpeg(
        dir.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=160x120:d=1:r=30",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
            "red.mp4",
        ],
    );
    run_ffmpeg(
        dir.path(),
        &[
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=1",
            "-c:a",
            "aac",
            "tone.m4a",
        ],
    );
    run_nile(dir.path(), &project, &["init", "--force"]);
    run_nile(dir.path(), &project, &["import", "red.mp4", "tone.m4a"]);
    run_nile(
        dir.path(),
        &project,
        &[
            "sequence", "add", "Review", "--fps", "30", "--width", "160", "--height", "120",
        ],
    );
    run_nile(dir.path(), &project, &["sequence", "use", "2"]);
    run_nile(
        dir.path(),
        &project,
        &["add", "red.mp4", "--in", "0", "--out", "1"],
    );
    let project_json: Value =
        serde_json::from_str(&run_nile_out(dir.path(), &project, &["show", "--json"]))
            .expect("project JSON");
    let asset_id = |name: &str| -> u32 {
        project_json["media"]
            .as_array()
            .expect("media")
            .iter()
            .find(|asset| {
                asset["path"]
                    .as_str()
                    .is_some_and(|path| Path::new(path).file_name() == Some(name.as_ref()))
            })
            .and_then(|asset| asset["id"].as_u64())
            .unwrap_or_else(|| panic!("no pooled {name}: {project_json}")) as u32
    };
    let video = asset_id("red.mp4");
    let audio = asset_id("tone.m4a");
    let transcript = dir.path().join("transcript.json");
    std::fs::write(
        &transcript,
        r#"{"words":[{"text":"hello","start":"1/5","end":"1/2"}]}"#,
    )
    .expect("transcript input");
    let transcript_hash = run_nile_out(
        dir.path(),
        &project,
        &[
            "analysis",
            "import",
            "--asset",
            &video.to_string(),
            transcript.to_str().expect("utf-8 transcript path"),
        ],
    );
    assert!(transcript_hash.trim().starts_with("t1-"));
    let audio_product = run_nile_out(
        dir.path(),
        &project,
        &[
            "analysis",
            "analyze-audio",
            "--asset",
            &audio.to_string(),
            "--window",
            "0.25",
        ],
    );
    let audio_product = audio_product.trim().to_string();
    assert!(audio_product.starts_with("a1-"), "{audio_product}");

    let mut server = Command::new(nile_bin())
        .current_dir(dir.path())
        .arg("--project")
        .arg(&project)
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve");
    let stream = wait_for_socket(&project, &mut server);
    drop(stream);

    let mut mcp = Mcp::spawn(dir.path(), &project);
    let initialize = mcp.request(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {"protocolVersion": "2024-11-05"}
    }));
    assert_eq!(initialize["result"]["serverInfo"]["name"], "nile-mcp");

    let (is_error, sheet) = tool_result(&mcp.request(tool_call(
        2,
        "look_sheet",
        Some(json!({
            "sequence": 2,
            "times": ["1/2"],
            "columns": 1,
            "width": 160,
            "height": 90
        })),
    )));
    assert!(!is_error, "{sheet}");
    assert_eq!(sheet["sequence"], 2);
    assert_eq!(sheet["format"], "ppm");
    assert_eq!(sheet["columns"], 1);
    assert_eq!(sheet["cell_width"], 160);
    assert_eq!(sheet["cell_height"], 90);
    let cells = sheet["cells"].as_array().expect("cells");
    assert_eq!(cells.len(), 1);
    assert_eq!(cells[0]["frame"], 15);
    assert_eq!(cells[0]["label"], "0.5s");
    let image = Path::new(sheet["image"].as_str().expect("sheet image"));
    assert!(image.is_file(), "{sheet}");
    assert_eq!(
        sheet["bytes"],
        std::fs::metadata(image).expect("image metadata").len()
    );

    let (is_error, slice) = tool_result(&mcp.request(tool_call(
        3,
        "listen_transcript",
        Some(json!({
            "asset": video,
            "start": "0/1",
            "duration": "1/1"
        })),
    )));
    assert!(!is_error, "{slice}");
    assert_eq!(slice["asset"], video);
    assert_eq!(slice["total_words"], 1);
    assert_eq!(slice["truncated"], false);
    assert_eq!(slice["words"][0]["text"], "hello");
    assert!(
        slice["transcript"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("t1-")),
        "{slice}"
    );

    let (is_error, levels) = tool_result(&mcp.request(tool_call(
        4,
        "listen_levels",
        Some(json!({
            "product": audio_product,
            "start": "0/1",
            "duration": "1/2",
            "max_windows": 2
        })),
    )));
    assert!(!is_error, "{levels}");
    assert_eq!(levels["product"], audio_product);
    let windows = levels["windows"].as_array().expect("windows");
    assert_eq!(windows.len(), 2);
    assert_eq!(levels["summary"]["windows"], 2);
    assert_eq!(windows[0]["start"], "0/1");
    assert_eq!(windows[0]["end"], "1/4");
    assert_eq!(windows[1]["end"], "1/2");

    assert!(mcp.finish().success());
    let _ = server.kill();
    let _ = server.wait();
}

#[test]
fn mcp_partial_frame_cannot_wedge() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_nile(dir.path(), &project, &["init", "--force"]);
    let mut server = Command::new(nile_bin())
        .current_dir(dir.path())
        .arg("--project")
        .arg(&project)
        .arg("serve")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn nile serve");
    let stream = wait_for_socket(&project, &mut server);
    drop(stream);

    let mut mcp = Mcp::spawn(dir.path(), &project);
    let stdin = mcp.stdin.as_mut().expect("stdin");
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
    drop(mcp);
    let _ = server.kill();
    let _ = server.wait();
    let status = status.expect("nile-mcp must not wedge on a partial frame");
    assert!(
        !status.success(),
        "a partial frame is reported instead of hanging: {status:?}"
    );
}

#[test]
fn timeout_drops_the_desynced_connection() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_nile(dir.path(), &project, &["init", "--force"]);
    run_nile(
        dir.path(),
        &project,
        &[
            "sequence", "add", "Review", "--fps", "30", "--width", "1280", "--height", "720",
        ],
    );
    run_nile(dir.path(), &project, &["sequence", "use", "2"]);
    let mut server = spawn_server(dir.path(), &project);
    let mut mcp = Mcp::spawn_with_timeouts(dir.path(), &project, Some(100), None);
    let ping = mcp.request(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));

    signal(server.id(), "-STOP");
    let started = Instant::now();
    let response = mcp.request(tool_call(2, "project_show", None));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "read timeout did not bound the stalled server: {:?}",
        started.elapsed()
    );
    let (is_error, body) = tool_result(&response);
    assert!(is_error, "{body}");
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("nile server call failed")),
        "{body}"
    );
    assert!(
        body["error"]["message"]
            .as_str()
            .is_some_and(|message| message.contains("connection is closed")),
        "{body}"
    );

    // Resuming the server must not make the bridge read the stale id 2
    // reply as the answer to a later call: the bridge exits after one error.
    signal(server.id(), "-CONT");
    let status = mcp.finish();
    assert!(
        !status.success(),
        "the bridge closes its broken connection after a timeout: {status:?}"
    );
    let _ = server.kill();
    let _ = server.wait();
}

#[test]
fn nile_mcp_bounds_server_write_timeout() {
    let dir = tempdir();
    let project = dir.path().join("nile.json");
    run_nile(dir.path(), &project, &["init", "--force"]);
    let mut server = spawn_server(dir.path(), &project);
    let mut mcp = Mcp::spawn_with_timeouts(dir.path(), &project, Some(5000), Some(100));
    let ping = mcp.request(json!({"jsonrpc": "2.0", "id": 1, "method": "ping"}));
    assert_eq!(ping["result"], json!({}));

    signal(server.id(), "-STOP");
    let started = Instant::now();
    let product = "p".repeat(2 * 1024 * 1024);
    let response = mcp.request(tool_call(
        2,
        "listen_levels",
        Some(json!({"product": product})),
    ));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "write timeout did not bound the stalled reader: {:?}",
        started.elapsed()
    );
    let (is_error, body) = tool_result(&response);
    assert!(is_error, "{body}");
    assert!(
        body["error"]["message"].as_str().is_some_and(|message| {
            message.contains("nile server call failed") && message.contains("connection is closed")
        }),
        "{body}"
    );
    signal(server.id(), "-CONT");
    assert!(
        !mcp.finish().success(),
        "the bridge closes its broken connection after a write timeout"
    );
    let _ = server.kill();
    let _ = server.wait();
}
