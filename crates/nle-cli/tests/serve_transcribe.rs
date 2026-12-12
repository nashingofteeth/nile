//! `transcribe` over the wire: the serve request resolves a media group and
//! ranges, runs the same sidecar body as the CLI, and answers with the stored
//! transcript address. The fake shell sidecar keeps the test model-free.

mod common;

use std::fs;

use common::Sandbox;
use common::rpc::call;
use serde_json::json;

const FAKE_SIDECAR: &str = r#"#!/bin/sh
set -eu
if [ -n "${NILE_FAKE_LOG:-}" ]; then
  printf '%s\n' "$@" >> "$NILE_FAKE_LOG"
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

#[test]
fn serve_transcribes_a_media_group_and_refuses_bad_inputs() {
    let sandbox = Sandbox::multi_part();
    sandbox.ok(&["init"]);
    sandbox.ok(&["import", "--group", "MIC 1", "cam3_a.mp4", "cam3_b.mp4"]);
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
            "audio_group": 1,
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
    assert!(
        args.lines().any(|line| line.ends_with(".wav")),
        "the group became one WAV: {args}"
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
