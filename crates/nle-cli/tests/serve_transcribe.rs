//! `transcribe` over the wire: the serve request resolves a media group and
//! ranges, runs the same sidecar body as the CLI, and answers with the stored
//! transcript address. The fake shell sidecar keeps the test model-free.

mod common;

use std::fs;
use std::path::Path;

use common::Sandbox;
use common::rpc::call;
use serde_json::{Value, json};

const FAKE_SIDECAR: &str = r#"#!/bin/sh
set -eu
if [ -n "${NILE_FAKE_LOG:-}" ]; then
  printf '%s\n' "$@" >> "$NILE_FAKE_LOG"
fi
if [ -n "${NILE_FAKE_MARKER:-}" ]; then
  touch "$NILE_FAKE_MARKER"
  sleep 2
fi
outdir=""
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --out-dir) outdir="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) shift 2 ;;
  esac
done
if [ -n "$outdir" ]; then
  mkdir -p "$outdir"
  printf '{"id":0,"start":0.0,"end":1.0,"text":"hello","words":[{"w":"hello","start":0.0,"end":1.0}]}\n' \
    > "$outdir/transcript.jsonl"
elif [ -n "$out" ]; then
  mkdir -p "$(dirname "$out")"
  printf '{"start":0.0,"end":1.0,"speaker":"speaker_0"}\n' > "$out"
else
  exit 2
fi
"#;

/// A second group whose id differs from asset #1, with its second part moved
/// to group 4 s so the concatenated WAV has a silent 3–4 s window.
fn group_with_a_gap(s: &Sandbox) -> u32 {
    s.ok(&["init"]);
    s.ok(&["import", "--group", "MIC 1", "cam3_a.mp4", "cam3_b.mp4"]);
    let path = s.file(common::P);
    let mut project: Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("the project")).expect("JSON");
    let mut second = project["groups"][0].clone();
    second["id"] = json!(2);
    second["name"] = json!("MIC 2");
    second["parts"][1]["group_start"] = json!("4/1");
    project["groups"]
        .as_array_mut()
        .expect("groups")
        .push(second);
    fs::write(&path, serde_json::to_string_pretty(&project).expect("JSON"))
        .expect("write the project");
    2
}

#[test]
fn serve_transcribes_a_media_group_and_refuses_bad_inputs() {
    let sandbox = Sandbox::multi_part();
    let group = group_with_a_gap(&sandbox);
    let script = sandbox.file("fake-sidecar.sh");
    fs::write(&script, FAKE_SIDECAR).expect("write the fake sidecar");
    let log = sandbox.file("fake.log");
    let mut serve = sandbox.serve_with_env(&[
        ("NILE_PYTHON", "/bin/sh"),
        ("NILE_TRANSCRIBE", script.to_str().expect("UTF-8 script")),
        ("NILE_DIARIZE", script.to_str().expect("UTF-8 script")),
        ("NILE_FAKE_LOG", log.to_str().expect("UTF-8 log")),
    ]);

    let reply = call(
        &mut serve,
        1,
        "transcribe",
        Some(json!({
            "asset": 1,
            "audio_group": group,
            "ranges": [{"start": "0/1", "end": "1/1"}],
            "language": "en",
            "diarize": true
        })),
    );
    let transcript = reply["result"]["transcript"]
        .as_str()
        .unwrap_or_else(|| panic!("transcript address: {reply}"))
        .to_string();
    assert!(transcript.starts_with("t1-"), "{reply}");
    let turns = reply["result"]["turns"]
        .as_str()
        .unwrap_or_else(|| panic!("turns path: {reply}"));
    assert!(turns.contains("turns-t1-"), "{reply}");

    // The group reached the sidecar as a real WAV and the ranges/language
    // crossed the wire untouched.
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    assert!(args.contains("--ranges\n0:1\n"), "ranges forwarded: {args}");
    assert!(args.contains("--language\nen\n"), "{args}");
    let lines: Vec<&str> = args.lines().collect();
    let wav = lines
        .iter()
        .position(|line| *line == "--in")
        .map(|index| lines[index + 1])
        .expect("an --in value");
    let wav = common::wav::read(Path::new(wav));
    assert!(
        (wav.duration - 7.0).abs() < 0.01,
        "group end is 7 s, got {}",
        wav.duration
    );
    assert!(
        wav.silent_at(3.25, 0.5),
        "the 3–4 s gap is silence in the group WAV"
    );
    assert!(
        !wav.silent_at(1.0, 0.2),
        "the fixture's first part still has sound"
    );

    // Overlapping windows normalize before they reach the child (and before
    // the cache key), so `0:2,1:3` is the same sidecar argument as `0:3`.
    let merged = call(
        &mut serve,
        4,
        "transcribe",
        Some(json!({
            "asset": 1,
            "audio_group": group,
            "ranges": [
                {"start": "0/1", "end": "2/1"},
                {"start": "1/1", "end": "3/1"}
            ]
        })),
    );
    assert!(merged["result"]["transcript"].is_string(), "{merged}");
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    assert!(args.contains("--ranges\n0:3\n"), "{args}");

    // A reversed range would make transcribe.py fall back to the whole file;
    // it is a request error, named before any child runs.
    let refused = call(
        &mut serve,
        5,
        "transcribe",
        Some(json!({
            "asset": 1,
            "audio_group": group,
            "ranges": [{"start": "2/1", "end": "1/1"}]
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("2:1"),
        "{refused}"
    );

    // An empty span is the same caller error: `1:1` must not reach the
    // sidecar and silently become the whole file.
    let refused = call(
        &mut serve,
        6,
        "transcribe",
        Some(json!({
            "asset": 1,
            "audio_group": group,
            "ranges": [{"start": "1/1", "end": "1/1"}]
        })),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("1:1"),
        "{refused}"
    );

    // An unknown group is the caller's error, before any child runs.
    let refused = call(
        &mut serve,
        2,
        "transcribe",
        Some(json!({"asset": 1, "audio_group": 99})),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("media group #99"),
        "{refused}"
    );

    // A relative audio path would resolve on the server, not the client.
    let refused = call(
        &mut serve,
        3,
        "transcribe",
        Some(json!({"asset": 1, "audio": "mic.wav"})),
    );
    assert_eq!(refused["error"]["code"], -32602, "{refused}");
    assert!(
        refused["error"]["message"]
            .as_str()
            .expect("message")
            .contains("must be absolute"),
        "{refused}"
    );

    assert!(serve.finish().success(), "serve exits cleanly");
}

#[cfg(unix)]
#[test]
fn a_slow_transcribe_does_not_block_a_second_socket_connection() {
    use std::process::Child;
    use std::time::{Duration, Instant};

    use nle_core::{Seconds, TimeRange};
    use nle_protocol::{Call, Reply};

    struct Guard(Option<Child>);
    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut child) = self.0.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
    }

    let sandbox = Sandbox::multi_part();
    let group = group_with_a_gap(&sandbox);
    let script = sandbox.file("fake-sidecar.sh");
    fs::write(&script, FAKE_SIDECAR).expect("write the fake sidecar");
    let marker = sandbox.file("transcribe-started");
    let socket = nle_store::state::session_socket_path(&sandbox.file(common::P));
    let _server = Guard(Some(common::spawn_socket_server(
        &sandbox,
        &[
            ("NILE_PYTHON", "/bin/sh"),
            ("NILE_TRANSCRIBE", script.to_str().expect("UTF-8 script")),
            ("NILE_FAKE_MARKER", marker.to_str().expect("UTF-8 marker")),
        ],
    )));

    let mut transcriber = common::socket_client(&socket, Duration::from_secs(20));
    transcriber.hello().expect("transcriber hello");
    let mut watcher = common::socket_client(&socket, Duration::from_secs(20));
    watcher.hello().expect("watcher hello");

    let worker = std::thread::spawn(move || {
        transcriber.call(Call::Transcribe {
            asset: 1,
            audio: None,
            audio_group: Some(group),
            ranges: vec![TimeRange {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
            }],
            model: None,
            glossary: None,
            language: None,
            diarize: false,
            diarization_out: None,
            force: false,
        })
    });

    // Wait for the child to start, so `show` races a run that is definitely
    // in flight rather than one that may not have been dispatched.
    let deadline = Instant::now() + Duration::from_secs(5);
    while !marker.exists() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(marker.exists(), "the transcribe child never started");
    let start = Instant::now();
    watcher.show().expect("project.show during transcribe");
    let elapsed = start.elapsed();
    assert!(
        elapsed < Duration::from_secs(1),
        "project.show waited {elapsed:?} for the transcribe child"
    );
    assert!(
        !worker.is_finished(),
        "transcribe finished before the concurrent read; make the script slower"
    );

    let result = worker.join().expect("transcribe worker");
    assert!(
        matches!(result, Ok(Reply::Transcribe(_))),
        "transcribe result: {result:?}"
    );
}

#[cfg(unix)]
#[test]
fn socket_transcribe_adopts_a_foreign_project_write() {
    use std::process::Child;
    use std::time::Duration;

    use nle_core::{Seconds, TimeRange};
    use nle_protocol::{Call, Reply};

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
    let script = sandbox.file("fake-sidecar.sh");
    fs::write(&script, FAKE_SIDECAR).expect("write the fake sidecar");
    let socket = nle_store::state::session_socket_path(&sandbox.file(common::P));
    let _server = Guard(Some(common::spawn_socket_server(
        &sandbox,
        &[
            ("NILE_PYTHON", "/bin/sh"),
            ("NILE_TRANSCRIBE", script.to_str().expect("UTF-8 script")),
        ],
    )));
    let mut client = common::socket_client(&socket, Duration::from_secs(20));
    client.hello().expect("hello");

    // A one-shot CLI import adds asset #4 while the socket server is live.
    sandbox.ok(&["import", "wide169.mp4"]);
    let reply = client
        .call(Call::Transcribe {
            asset: 4,
            audio: Some(sandbox.file("red.mp4")),
            audio_group: None,
            ranges: vec![TimeRange {
                start: Seconds::from_integer(0),
                end: Seconds::from_integer(1),
            }],
            model: None,
            glossary: None,
            language: None,
            diarize: false,
            diarization_out: None,
            force: false,
        })
        .expect("transcribe adopts the foreign asset");
    assert!(matches!(reply, Reply::Transcribe(_)), "{reply:?}");
}
