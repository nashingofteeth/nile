//! Behaviour: `nile transcribe` through a fake Python sidecar.
//!
//! The CLI must build the child argv, extract a 16 kHz mono proxy with
//! ffmpeg, validate the sidecar's words against the clock asset, store them in
//! the content-addressed transcript store, print the `t1-…` hash, and (with
//! `--diarize`) write turns JSONL. A shell script stands in for Python, so the
//! test needs no model download and no ML install.

mod common;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use common::*;
use serde_json::Value;

const FAKE_SIDECAR: &str = r#"#!/bin/sh
set -eu
log="${NILE_FAKE_LOG:-}"
if [ -n "$log" ]; then
  { printf '%s\n' "$0"; printf '%s\n' "$@"; } >> "$log"
fi
wav=""
outdir=""
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    --in) wav="$2"; shift 2 ;;
    --out-dir) outdir="$2"; shift 2 ;;
    --out) out="$2"; shift 2 ;;
    *) shift 2 ;;
  esac
done
if [ -z "$wav" ] || [ ! -f "$wav" ]; then
  echo "fake sidecar: --in $wav is not a file" >&2
  exit 2
fi
if [ -n "$outdir" ]; then
  mkdir -p "$outdir"
  end="${NILE_FAKE_END:-1.0}"
  printf '{"id":0,"start":0.0,"end":%s,"text":"hello","words":[{"w":"hello","start":0.0,"end":%s}]}\n' "$end" "$end" > "$outdir/transcript.jsonl"
  echo "fake transcribe: wrote 1 segment"
elif [ -n "$out" ]; then
  mkdir -p "$(dirname "$out")"
  printf '{"start":0.0,"end":1.0,"speaker":"speaker_0"}\n' > "$out"
  echo "fake diarize: wrote 1 turn"
else
  echo "fake sidecar: missing --out-dir/--out" >&2
  exit 2
fi
"#;

fn fake_sidecar(s: &Sandbox) -> PathBuf {
    let path = s.file("fake_sidecar.sh");
    fs::write(&path, FAKE_SIDECAR).expect("write the fake sidecar");
    path
}

fn run_env(s: &Sandbox, args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_nile"));
    command
        .current_dir(s.path())
        .arg("--project")
        .arg(P)
        .args(args);
    for (key, value) in envs {
        command.env(key, value);
    }
    command.output().expect("spawn nile")
}

fn sidecar_env<'a>(fake: &'a Path, log: &'a Path) -> Vec<(&'a str, &'a str)> {
    vec![
        ("NILE_PYTHON", "/bin/sh"),
        ("NILE_TRANSCRIBE", fake.to_str().expect("UTF-8 fake path")),
        ("NILE_DIARIZE", fake.to_str().expect("UTF-8 fake path")),
        ("NILE_FAKE_LOG", log.to_str().expect("UTF-8 log path")),
    ]
}

fn transcript_hash(stdout: &str) -> String {
    stdout
        .lines()
        .find(|line| line.starts_with("t1-"))
        .map(str::to_owned)
        .unwrap_or_else(|| panic!("no t1- hash in:\n{stdout}"))
}

#[test]
fn transcribe_stores_words_on_the_video_asset_and_writes_diarization() {
    let s = Sandbox::new();
    s.base(); // red #1 (5 s, with audio), green #2, blue #3
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    // The fake is only reached if the 16 kHz proxy was actually extracted.
    let out = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio",
            "red.mp4",
            "--model",
            "fake/model",
            "--glossary",
            "DMC, pinking shears",
            "--language",
            "en",
            "--diarize",
        ],
        &sidecar_env(&fake, &log),
    );
    assert!(out.status.success(), "{}", merged(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    let hash = transcript_hash(&stdout);

    let state = nle_core::state::state_dir(&s.file(P));
    let stored = state.join("analysis/transcripts").join(&hash);
    let transcript: Value =
        serde_json::from_str(&fs::read_to_string(&stored).expect("the stored transcript"))
            .expect("a transcript JSON object");
    assert_eq!(transcript["version"], 1);
    assert_eq!(transcript["asset"], 1, "words use the video asset's clock");
    assert_eq!(transcript["words"][0]["text"], "hello");
    assert_eq!(transcript["words"][0]["start"], "0/1");
    assert_eq!(transcript["words"][0]["end"], "1/1");

    let turns = state.join("analysis").join(format!("turns-{hash}.jsonl"));
    assert!(turns.is_file(), "default turns path {turns:?}");
    assert!(
        stdout.contains(&turns.display().to_string()),
        "the command prints the turns path:\n{stdout}"
    );
    let turn: Value =
        serde_json::from_str(fs::read_to_string(&turns).expect("the turns file").trim())
            .expect("a turn object");
    assert_eq!(turn["speaker"], "speaker_0");

    // The fake logged the script path and every child argument. This is the
    // argv guard: no shell string, the WAV path, and the decoder options.
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    let lines: Vec<&str> = args.lines().collect();
    for expected in [
        "--in",
        "--out-dir",
        "--model",
        "fake/model",
        "--glossary",
        "DMC, pinking shears",
        "--language",
        "en",
    ] {
        assert!(
            lines.contains(&expected),
            "child argv is missing {expected:?}:\n{args}"
        );
    }
    let wav = lines
        .iter()
        .position(|line| *line == "--in")
        .map(|index| lines[index + 1])
        .expect("an --in value");
    assert!(wav.ends_with(".wav"), "the child gets a WAV: {wav}");

    // An explicit output is written even when the default turns path exists.
    let custom = s.file("custom-turns.jsonl");
    let explicit = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio",
            "red.mp4",
            "--diarize",
            "--diarization-out",
            "custom-turns.jsonl",
        ],
        &sidecar_env(&fake, &log),
    );
    assert!(explicit.status.success(), "{}", merged(&explicit));
    assert!(custom.is_file(), "explicit turns path {custom:?}");
    assert!(
        String::from_utf8_lossy(&explicit.stdout).contains("custom-turns.jsonl"),
        "the explicit turns path is printed"
    );
}

#[test]
fn transcribe_refuses_words_past_the_asset() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let mut env = sidecar_env(&fake, &log);
    env.push(("NILE_FAKE_END", "99.0"));
    let out = run_env(
        &s,
        &["transcribe", "--asset", "1", "--audio", "red.mp4"],
        &env,
    );
    assert!(!out.status.success(), "{}", merged(&out));
    let text = merged(&out);
    assert!(
        text.contains("ends past the asset"),
        "the refusal names the past-the-end word:\n{text}"
    );
    let state = nle_core::state::state_dir(&s.file(P));
    assert!(
        !state.join("analysis/transcripts").exists(),
        "a rejected transcript is not stored"
    );
}

#[test]
fn transcribe_refuses_missing_audio() {
    let s = Sandbox::new();
    s.base();
    let out = s.run(&["transcribe", "--asset", "1", "--audio", "missing.wav"]);
    assert!(!out.status.success(), "{}", merged(&out));
    let text = merged(&out);
    assert!(
        text.contains("audio file") && text.contains("missing"),
        "a missing --audio is named:\n{text}"
    );
}

#[test]
fn transcribe_refuses_an_audio_only_asset() {
    let s = Sandbox::new();
    s.base();
    s.ok(&["import", "audio_only.m4a"]); // pool #4: no video stream
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let out = run_env(
        &s,
        &["transcribe", "--asset", "4", "--audio", "audio_only.m4a"],
        &sidecar_env(&fake, &log),
    );
    assert!(!out.status.success(), "{}", merged(&out));
    let text = merged(&out);
    assert!(
        text.contains("is not a video asset"),
        "an audio-only --asset is refused:\n{text}"
    );
    assert!(!log.exists(), "the refusal happens before the sidecar runs");
}

#[test]
fn transcribe_reuses_the_cached_sidecar_until_forced() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let env = sidecar_env(&fake, &log);
    let args = ["transcribe", "--asset", "1", "--audio", "red.mp4"];

    let first = run_env(&s, &args, &env);
    assert!(first.status.success(), "{}", merged(&first));
    let first_hash = transcript_hash(&String::from_utf8_lossy(&first.stdout));
    let calls = |log: &Path| {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "--out-dir")
            .count()
    };
    assert_eq!(calls(&log), 1, "one transcribe sidecar run");

    let second = run_env(&s, &args, &env);
    assert!(second.status.success(), "{}", merged(&second));
    assert_eq!(
        transcript_hash(&String::from_utf8_lossy(&second.stdout)),
        first_hash,
        "the cached words hash the same"
    );
    assert_eq!(calls(&log), 1, "the cache skips the sidecar");

    let mut forced = args.to_vec();
    forced.push("--force");
    let third = run_env(&s, &forced, &env);
    assert!(third.status.success(), "{}", merged(&third));
    assert_eq!(calls(&log), 2, "--force re-runs the sidecar");
}
