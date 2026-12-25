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
  if [ "${NILE_FAKE_BAD_JSON:-}" = "1" ]; then
    printf 'not json\n' > "$outdir/transcript.jsonl"
    echo "fake transcribe: wrote invalid json"
  elif [ "${NILE_FAKE_MIXED:-}" = "1" ]; then
    printf '{"id":0,"start":0.0,"end":1.0,"text":"hello gone","words":[{"w":"hello","start":0.0,"end":1.0},{"w":"gone","start":99.0,"end":100.0}]}\n' > "$outdir/transcript.jsonl"
    echo "fake transcribe: wrote 1 valid and 1 invalid word"
  else
    end="${NILE_FAKE_END:-1.0}"
    printf '{"id":0,"start":0.0,"end":%s,"text":"hello","words":[{"w":"hello","start":0.0,"end":%s}]}\n' "$end" "$end" > "$outdir/transcript.jsonl"
    echo "fake transcribe: wrote 1 segment"
  fi
elif [ -n "$out" ]; then
  mkdir -p "$(dirname "$out")"
  if [ "${NILE_FAKE_NO_TURNS:-}" = "1" ]; then
    : > "$out"
    echo "fake diarize: wrote 0 turns"
  else
    spk="${NILE_FAKE_SPK:-0}"
    printf '{"start":0.0,"end":1.0,"speaker":"speaker_%s"}\n' "$spk" > "$out"
    echo "fake diarize: wrote 1 turn"
  fi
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

    let state = nle_store::state::state_dir(&s.file(P));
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
        text.contains("dropped 1") && text.contains("no valid words"),
        "the only word is dropped, leaving no valid words:\n{text}"
    );
    let state = nle_store::state::state_dir(&s.file(P));
    assert!(
        !state.join("analysis/transcripts").exists(),
        "a rejected transcript is not stored"
    );
}

#[test]
fn transcribe_drops_invalid_words_with_a_count() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let mut env = sidecar_env(&fake, &log);
    env.push(("NILE_FAKE_MIXED", "1"));
    let out = run_env(
        &s,
        &["transcribe", "--asset", "1", "--audio", "red.mp4"],
        &env,
    );
    assert!(out.status.success(), "{}", merged(&out));
    let text = merged(&out);
    assert!(
        text.contains("dropped 1"),
        "the invalid token is reported, not fatal:\n{text}"
    );
    let hash = transcript_hash(&String::from_utf8_lossy(&out.stdout));
    let state = nle_store::state::state_dir(&s.file(P));
    let transcript: Value = serde_json::from_str(
        &fs::read_to_string(state.join("analysis/transcripts").join(&hash))
            .expect("the stored transcript"),
    )
    .expect("a transcript object");
    let words = transcript["words"].as_array().expect("words");
    assert_eq!(
        words.len(),
        1,
        "only the valid word is stored: {transcript}"
    );
    assert_eq!(words[0]["text"], "hello");
}

#[test]
fn an_invalid_sidecar_transcript_is_not_cached() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let env = sidecar_env(&fake, &log);
    let args = ["transcribe", "--asset", "1", "--audio", "red.mp4"];
    let mut bad = env.clone();
    bad.push(("NILE_FAKE_BAD_JSON", "1"));

    let first = run_env(&s, &args, &bad);
    assert!(!first.status.success(), "{}", merged(&first));
    assert!(
        merged(&first).contains("invalid transcript"),
        "the parse failure is named:\n{}",
        merged(&first)
    );
    let cache = nle_store::state::cache_dir(&s.file(P)).join("transcribe");
    let cached: Vec<PathBuf> = fs::read_dir(&cache)
        .expect("the transcribe cache")
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "jsonl"))
        .collect();
    assert!(cached.is_empty(), "a bad decode is not cached: {cached:?}");

    let second = run_env(&s, &args, &env);
    assert!(second.status.success(), "{}", merged(&second));
    assert!(transcript_hash(&String::from_utf8_lossy(&second.stdout)).starts_with("t1-"));
    let calls = fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter(|line| *line == "--out-dir")
        .count();
    assert_eq!(calls, 2, "the failed decode is retried, not served");
}

#[test]
fn diarization_with_zero_turns_is_refused_and_keeps_the_previous_file() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let env = sidecar_env(&fake, &log);
    let args = [
        "transcribe",
        "--asset",
        "1",
        "--audio",
        "red.mp4",
        "--diarize",
        "--diarization-out",
        "turns.jsonl",
    ];

    let first = run_env(&s, &args, &env);
    assert!(first.status.success(), "{}", merged(&first));
    let previous = fs::read_to_string(s.file("turns.jsonl")).expect("the first turns file");
    assert!(previous.contains("speaker_0"), "{previous}");

    let mut zero = env.clone();
    zero.push(("NILE_FAKE_NO_TURNS", "1"));
    let second = run_env(&s, &args, &zero);
    assert!(!second.status.success(), "{}", merged(&second));
    assert!(
        merged(&second).contains("produced no turns"),
        "zero turns are a refusal:\n{}",
        merged(&second)
    );
    assert_eq!(
        fs::read_to_string(s.file("turns.jsonl")).expect("the previous turns file"),
        previous,
        "the previous turns file is untouched"
    );
}

#[test]
fn diarization_reruns_when_the_diarizer_script_or_audio_changes() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let mut env_a = sidecar_env(&fake, &log);
    env_a.push(("NILE_FAKE_SPK", "A"));
    let mut env_b = sidecar_env(&fake, &log);
    env_b.push(("NILE_FAKE_SPK", "B"));
    let calls = |log: &Path| {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "--out")
            .count()
    };
    let args_a = [
        "transcribe",
        "--asset",
        "1",
        "--audio",
        "red.mp4",
        "--diarize",
    ];
    let args_b = [
        "transcribe",
        "--asset",
        "1",
        "--audio",
        "red2.mp4",
        "--diarize",
    ];

    let first = run_env(&s, &args_a, &env_a);
    assert!(first.status.success(), "{}", merged(&first));
    let hash = transcript_hash(&String::from_utf8_lossy(&first.stdout));
    let turns = nle_store::state::state_dir(&s.file(P))
        .join("analysis")
        .join(format!("turns-{hash}.jsonl"));
    assert!(
        fs::read_to_string(&turns)
            .expect("the first turns file")
            .contains("speaker_A")
    );
    assert_eq!(calls(&log), 1, "the first run diarizes");

    let second = run_env(&s, &args_a, &env_a);
    assert!(second.status.success(), "{}", merged(&second));
    assert_eq!(calls(&log), 1, "unchanged audio/script reuses the turns");

    // A changed sidecar script invalidates the default turns.
    let mut changed = fs::read_to_string(&fake).expect("the fake script");
    changed.push_str("\n# changed\n");
    fs::write(&fake, changed).expect("rewrite the fake script");
    let third = run_env(&s, &args_a, &env_a);
    assert!(third.status.success(), "{}", merged(&third));
    assert_eq!(calls(&log), 2, "a changed diarizer script reruns");
    assert!(
        fs::read_to_string(&turns)
            .expect("the script-changed turns file")
            .contains("speaker_A")
    );

    // A→B→A: both audios give the same words/transcript hash, but B's turns
    // must not be reused by A's marker when A runs again.
    fs::copy(s.file("red.mp4"), s.file("red2.mp4")).expect("copy the audio");
    let b = run_env(&s, &args_b, &env_b);
    assert!(b.status.success(), "{}", merged(&b));
    assert_eq!(calls(&log), 3, "the second audio reruns");
    assert!(
        fs::read_to_string(&turns)
            .expect("B's turns file")
            .contains("speaker_B")
    );

    let a_again = run_env(&s, &args_a, &env_a);
    assert!(a_again.status.success(), "{}", merged(&a_again));
    assert_eq!(
        calls(&log),
        4,
        "A after B reruns; it does not reuse B's turns"
    );
    let text = fs::read_to_string(&turns).expect("A's restored turns file");
    assert!(text.contains("speaker_A"), "A's turns are restored: {text}");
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

/// A second group whose id differs from asset #1, with its second part moved
/// to group 4 s so the concatenated WAV has a silent 3–4 s window.
fn group_with_a_gap(s: &Sandbox) -> u32 {
    s.ok(&["init"]);
    s.ok(&["import", "--group", "MIC 1", "cam3_a.mp4", "cam3_b.mp4"]);
    let path = s.file(P);
    let mut project: Value =
        serde_json::from_str(&fs::read_to_string(&path).expect("the project")).expect("JSON");
    let mut second = project["groups"][0].clone();
    second["id"] = serde_json::json!(2);
    second["name"] = serde_json::json!("MIC 2");
    second["parts"][1]["group_start"] = serde_json::json!("4/1");
    project["groups"]
        .as_array_mut()
        .expect("groups")
        .push(second);
    fs::write(&path, serde_json::to_string_pretty(&project).expect("JSON"))
        .expect("write the project");
    assert_eq!(
        1,
        project["media"][0]["id"]
            .as_u64()
            .expect("the first pooled asset id")
    );
    2
}

#[test]
fn transcribe_concatenates_a_media_group_on_its_clock() {
    let s = Sandbox::multi_part();
    let group = group_with_a_gap(&s);
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let out = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio-group",
            &group.to_string(),
        ],
        &sidecar_env(&fake, &log),
    );
    assert!(out.status.success(), "{}", merged(&out));
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("t1-"),
        "a group transcript is stored:\n{stdout}"
    );
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    let lines: Vec<&str> = args.lines().collect();
    let wav = lines
        .iter()
        .position(|line| *line == "--in")
        .map(|index| lines[index + 1])
        .expect("an --in value");
    assert!(wav.ends_with(".wav"), "the group becomes one WAV: {wav}");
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

    // The refusal names the id before any sidecar work.
    let missing = run_env(
        &s,
        &["transcribe", "--asset", "1", "--audio-group", "99"],
        &sidecar_env(&fake, &s.file("missing.log")),
    );
    assert!(!missing.status.success(), "{}", merged(&missing));
    let text = merged(&missing);
    assert!(
        text.contains("media group #99") && text.contains("group ls"),
        "an unknown group is named:\n{text}"
    );
}

#[test]
fn transcribe_ranges_use_the_catalog_time_grammar() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let env = sidecar_env(&fake, &log);

    let out = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio",
            "red.mp4",
            "--ranges",
            "0:1.5,2..3",
        ],
        &env,
    );
    assert!(out.status.success(), "{}", merged(&out));
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    assert!(
        args.contains("--ranges\n0:1.5,2:3\n"),
        "ranges are forwarded to the sidecar:\n{args}"
    );

    for bad in ["2:1", "nope", "-1:2"] {
        let refused = run_env(
            &s,
            &[
                "transcribe",
                "--asset",
                "1",
                "--audio",
                "red.mp4",
                "--ranges",
                bad,
            ],
            &env,
        );
        assert!(!refused.status.success(), "accepted {bad:?}");
        assert!(
            merged(&refused).contains("--ranges"),
            "the refusal names the flag:\n{}",
            merged(&refused)
        );
    }
}

#[test]
fn overlapping_ranges_merge_before_the_sidecar_and_cache_key() {
    let s = Sandbox::new();
    s.base();
    let fake = fake_sidecar(&s);
    let log = s.file("fake-args.log");
    let env = sidecar_env(&fake, &log);
    let calls = |log: &Path| {
        fs::read_to_string(log)
            .unwrap_or_default()
            .lines()
            .filter(|line| *line == "--out-dir")
            .count()
    };

    let overlapping = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio",
            "red.mp4",
            "--ranges",
            "0:2,1:3",
        ],
        &env,
    );
    assert!(overlapping.status.success(), "{}", merged(&overlapping));
    let args = fs::read_to_string(&log).expect("the fake sidecar log");
    assert!(args.contains("--ranges\n0:3\n"), "{args}");
    assert_eq!(calls(&log), 1);

    // `0:3` is the same normalized window, so it reuses the cached sidecar.
    let merged_run = run_env(
        &s,
        &[
            "transcribe",
            "--asset",
            "1",
            "--audio",
            "red.mp4",
            "--ranges",
            "0:3",
        ],
        &env,
    );
    assert!(merged_run.status.success(), "{}", merged(&merged_run));
    assert_eq!(calls(&log), 1, "the normalized range hits the cache");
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
