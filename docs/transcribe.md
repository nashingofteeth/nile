# Transcription and diarization (`nile transcribe`)

ASR and speaker turns are **analysis state**, not timeline edits. The ML lives
in `python/ml/transcribe.py` and `python/ml/diarize.py`; the Rust command is a
process boundary and a validator, with no ML dependency and no network code.

## Command

```text
nile transcribe --asset <pooled video asset> --audio <file>
                [--model REPO] [--glossary TEXT] [--language CODE]
                [--diarize] [--diarization-out PATH] [--force]
```

- `--asset` must be pooled and have a video stream. It fixes the **clock and
  the duration** of the words: the clip expert mines that camera asset, and a
  transcript stored on the mic asset would name the wrong source. An
  audio-only asset is refused before ffmpeg or Python runs.
- `--audio` is the mic/show recording (or the same video file). It only needs
  to share the asset's clock; nile does not re-time words.
- `--model` defaults to `mlx-community/whisper-large-v3-turbo`.
- `--glossary` becomes whisper's `initial_prompt`; `--language` is passed
  through (`en`, …). Both change the cache key.
- `--diarize` runs Nemotron on the same 16 kHz WAV and writes turns JSONL.
  The default path is `.nile/<stem>/analysis/turns-<t1-hash>.jsonl`; the
  command prints it on the line after the transcript hash.
- `--force` re-extracts the proxy and re-runs both sidecars. Without it, a
  cached sidecar JSONL and the default turns file are reused.

There is one audio file per run. A split mic (`--audio-group`) is deliberately
a follow-up; concatenating parts in exact PCM/offset order is cheap to add
later but the Berry run is single-part.

## Flow

1. Resolve the pooled asset, require a video stream and a probed duration.
2. Extract a mono 16 kHz PCM WAV with `nle_ffmpeg::trim::run_ffmpeg` (the same
   wrapper the trim/exporter use) into
   `.nile/<stem>/cache/transcribe/<key>.wav`. The temp write is renamed only
   after a non-empty file exists.
3. Run `NILE_PYTHON` (default `python3`) with the resolved script and an
   explicit argv — no shell. `NILE_TRANSCRIBE` / `NILE_DIARIZE` name the
   scripts; otherwise nile looks beside the executable and in
   `python/ml` of the checkout/cwd, never `PATH`.
4. Read `<key>.jsonl`, take each segment's word timestamps (a segment with no
   usable words falls back to its text/span), round to exact milliseconds and
   build `Transcript::new(asset, words)`.
5. `Transcript::validate(Some(asset_duration))` refuses empty, negative,
   zero-width and past-the-end words. A failed validation stores nothing.
6. Store through `TranscriptStore::at(project_path).import` and print the
   `t1-…` address. With `--diarize`, validate `{start,end,speaker}` on every
   non-empty turns line, atomically rename the temp file into place, and print
   its path.

The sidecar's **stdout is forwarded to stderr** line by line, so a long decode
has visible progress while the command's stdout stays the parseable hash (and
turns path). The child's stderr is inherited so a Python traceback is not
swallowed.

## Cache

`.nile/<stem>/cache/transcribe/<key>.{wav,jsonl}` is derived work, not state.
The key is `WORK_VERSION` + the audio's canonical path/size/mtime + model +
glossary + language + the sidecar file's size/mtime. `--force` bypasses the
hit. `nile cache prune` sweeps it with the other caches (`transcribe: …` in
the prune line); `analysis/` is never swept.

## Transcript and turns state

- Transcripts live in `.nile/<stem>/analysis/transcripts/t1-<16 hex>`; words
  are in asset source seconds as exact `"n/d"` rationals, and the address is
  the content hash of canonical JSON. This is the same store
  `nile analysis import` writes, so `--transcript`/`words-complete` consume
  either source.
- Turns are a plain JSONL product beside the transcripts:
  `turns-t1-<16 hex>.jsonl`, one `{start,end,speaker}` per line. An explicit
  `--diarization-out` is written every run (the user named it); the default
  path is reused without `--force`.
- Neither write bumps the project revision or goes through undo history.

## Errors

- missing `--asset` / audio-only asset / missing `--audio` file: a typed CLI
  refusal before any child process;
- no probed asset duration: refused, because words cannot be validated;
- missing Python or a bad interpreter: "install Python 3 or set NILE_PYTHON";
- sidecar nonzero exit: names the install command and the model; Python's own
  message/traceback is on stderr;
- missing sidecar script: names `NILE_TRANSCRIBE`/`NILE_DIARIZE` and the
  checkout location.
- malformed sidecar JSONL, non-finite/out-of-range times, or malformed turns:
  a parse error naming file and line.

## Tests

`crates/nle-cli/tests/behaviour_transcribe.rs` runs the built binary with a
fake shell sidecar selected through `NILE_PYTHON`/`NILE_TRANSCRIBE`:

- proves the child argv (`--in`, a real `.wav`, `--out-dir`, `--model`,
  `--glossary`, `--language`);
- proves words are stored on the `--asset` clock and the `t1-…` hash is
  printed;
- proves `--diarize` writes the default `analysis/turns-<hash>.jsonl` and
  prints the path;
- proves a word past the asset duration is refused and nothing is stored;
- proves an audio-only `--asset` is refused before the sidecar log exists;
- proves the sidecar cache is reused until `--force`.

The Python sidecars are not executed by the Rust tests (no model download);
`python/ml/README.md` has the manual install/run commands.

## Rust notes

- **Process, not a link:** `std::process::Command` with a fixed argv keeps the
  runtime dependency set frozen. `Stdio::piped()` for stdout + inherited stderr
  gives live progress without letting the child write the command's result
  line.
- **Decide then apply:** parsing/validating the sidecar JSONL
  (`read_transcript`, `exact_seconds`) is pure and unit-tested; the terminal
  side effect is only `TranscriptStore::import`/`rename`. This is the same
  split as `plan_for_armed`/`apply_extend_plan`.
- Times cross the float boundary once, at the sidecar API: milli-second
  rounding, then exact `Rational64`.
