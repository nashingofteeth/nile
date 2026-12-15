# Transcription and diarization (`nile transcribe`)

ASR and speaker turns are **analysis state**, not timeline edits. The ML lives
in `python/ml/transcribe.py` and `python/ml/diarize.py`; the Rust command is a
process boundary and a validator, with no ML dependency and no network code.

## Command

```text
nile transcribe --asset <pooled video asset>
                (--audio <file> | --audio-group <id>)
                [--ranges "START:END[,START:END…]"]
                [--model REPO] [--glossary TEXT] [--language CODE]
                [--diarize] [--diarization-out PATH] [--force]
```

- `--asset` must be pooled and have a video stream. It fixes the **clock and
  the duration** of the words: the clip expert mines that camera asset, and a
  transcript stored on the mic asset would name the wrong source. An
  audio-only asset is refused before ffmpeg or Python runs.
- `--audio` is the mic/show recording (or the same video file). It only needs
  to share the asset's clock; nile does not re-time words.
- `--audio-group <id>` is the split-recording form: the group's parts (a mic
  that rolled over files, or an ATEM camera) are trimmed to their file windows,
  delayed to their group starts and summed into one 16 kHz WAV. Disjoint parts
  stay exact on the group clock; a gap between parts is silence, not a shifted
  word. An unknown id, an empty group, a missing part or a part with no audio
  stream is a typed refusal before ffmpeg or Python runs. Exactly one of
  `--audio`/`--audio-group` is required.
- `--ranges` restricts the decode to source windows. The value uses the action
  catalog's time grammar (`START:END`, comma-separated; `START..END` when an
  end is itself an `mm:ss` value) through
  `nile_core::action::parse_time_ranges`; nile does not parse floats itself.
  Negative, empty or reversed ranges are refused before the sidecar runs. The
  list is sorted and overlapping/adjacent windows are merged (`0:2,1:3` is
  `0:3`), then passed to `transcribe.py --ranges` and used in the cache key,
  so equivalent spellings share one decode and a different window cannot
  reuse an old one.
- `--model` defaults to `mlx-community/whisper-large-v3-turbo`.
- `--glossary` becomes whisper's `initial_prompt`; `--language` is passed
  through (`en`, …). Both change the cache key.
- `--diarize` runs Nemotron on the same 16 kHz WAV and writes turns JSONL.
  The default path is `.nile/<project-id>/analysis/turns-<t1-hash>.jsonl`; the
  command prints it on the line after the transcript hash.
- `--force` re-extracts the proxy and re-runs both sidecars. Without it, a
  cached sidecar JSONL is reused when it still parses, and the default turns
  file is reused only when the audio and diarizer script still match its
  reuse key.

## Serve request

The additive protocol method `transcribe` carries the same fields
(`asset`, `audio` or `audio_group`, `ranges` as exact rationals, `model`,
`glossary`, `language`, `diarize`, `diarization_out`, `force`) and returns
`{transcript, turns?}`. The server validates and normalizes the ranges, then
the asset/group/audio, under the handler lock; a reversed/empty span is
invalid params naming that span. It drops the lock and runs the same
`run_transcribe` body the CLI uses, so words and turns land in the same
stores and a slow sidecar cannot stall another connection. Relative `audio`
and `diarization_out` paths are invalid params: the server's cwd is its own.
The request is additive, so `PROTOCOL_VERSION` stays 6.

## Flow

1. Resolve the pooled asset, require a video stream and a probed duration.
2. Extract a mono 16 kHz PCM WAV with `nle_ffmpeg::trim::run_ffmpeg` (the same
   wrapper the trim/exporter use) into
   `.nile/<project-id>/cache/transcribe/<key>.wav`. The temp write is renamed only
   after a non-empty file exists.
3. Run `NILE_PYTHON` (default `python3`) with the resolved script and an
   explicit argv — no shell. `NILE_TRANSCRIBE` / `NILE_DIARIZE` name the
   scripts; otherwise nile looks beside the executable and in
   `python/ml` of the checkout/cwd, never `PATH`.
4. Parse the staged `<key>.jsonl` **before** moving it into the cache; a
   malformed output leaves no cache entry, so the next run asks the sidecar
   again. A cached file that no longer parses is treated as a miss.
5. Take each segment's word timestamps (a segment with no usable words falls
   back to its text/span) and round to exact milliseconds. Invalid tokens
   (negative, zero-width, past-the-end) are dropped with a printed count;
   `Transcript::validate` stays strict for every other writer. No valid words
   left is a refusal and stores nothing.
6. Store through `TranscriptStore::at(project_path).import` and print the
   `t1-…` address. With `--diarize`, validate `{start,end,speaker}` on every
   non-empty turns line; zero turns is a refusal that leaves any previous
   turns file untouched. A clean decode is atomically renamed into place and
   its path printed.

The sidecar's **stdout is forwarded to stderr** line by line, so a long decode
has visible progress while the command's stdout stays the parseable hash (and
turns path). The child's stderr is inherited so a Python traceback is not
swallowed.

## Cache

`.nile/<project-id>/cache/transcribe/<key>.{wav,jsonl}` is derived work, not state.
The key is `WORK_VERSION` + the audio identity + model + glossary + language +
the exact range list + the sidecar file's size/mtime. A file's identity is its
canonical path/size/mtime; a group's is every part's identity plus its
group/file starts and duration, so moving a part on the group clock reruns it.
`--force` bypasses the hit. A bad JSONL is never renamed into the cache, and a
cached file that stops parsing is re-decoded.

The default turns-reuse marker is a cache entry named by the transcript hash.
It records the transcript hash, the audio/diarizer key and the turns path, and
reuse requires all three to match. That binds the marker to the exact file it
describes: in an A→B→A sequence where two audio files produce identical words
(the same turns path), B overwrites the marker, so A reruns instead of
reusing B's turns. A changed audio, sidecar or model, or a pruned marker,
reruns safely (only slower).

`nile cache prune` sweeps the cache with the other caches (`transcribe: …` in
the prune line), including crashed `.wav-*.tmp` files and `.transcribe-*`
staging directories left by a killed run. `analysis/` is never swept.

## Transcript and turns state

- Transcripts live in `.nile/<project-id>/analysis/transcripts/t1-<16 hex>`; words
  are in asset source seconds as exact `"n/d"` rationals, and the address is
  the content hash of canonical JSON. This is the same store
  `nile analysis import` writes, so `--transcript`/`words-complete` consume
  either source.
- Turns are a plain JSONL product beside the transcripts:
  `turns-t1-<16 hex>.jsonl`, one `{start,end,speaker}` per line. An explicit
  `--diarization-out` is written every run (the user named it); the default
  path is reused only when its marker matches the current key, transcript hash
  and path, and the file is non-empty.
- Neither write bumps the project revision or goes through undo history.

## Errors

- missing `--asset` / audio-only asset / missing `--audio` file: a typed CLI
  refusal before any child process;
- no probed asset duration: refused, because words cannot be validated;
- missing Python or a bad interpreter: "install Python 3 or set NILE_PYTHON";
- `transformers`' diarization loader needs `soundfile` and `soxr`; both are in
  `python/ml/requirements.txt`;
- sidecar nonzero exit: names the install command and the model; Python's own
  message/traceback is on stderr;
- missing sidecar script: names `NILE_TRANSCRIBE`/`NILE_DIARIZE` and the
  checkout location.
- malformed sidecar JSONL, non-finite/out-of-range times, or malformed turns:
  a parse error naming file and line;
- a decode/file with no valid words or no turns: a refusal that stores/writes
  nothing (a previous turns file survives).

## Known limits

- The diarizer writes its temp file beside the destination (for the default,
  under `analysis/`). A killed run can leave a `turns-*.jsonl` temp there;
  `nile cache prune` sweeps only the disposable cache, not `analysis/`.
- Turns are shape-validated (`{start,end,speaker}`) but not bounded by the
  asset duration. A mic longer than the video clock can produce turns past the
  video end; words are asset-bounded, turns are not.

## Tests

`crates/nle-cli/tests/behaviour_transcribe.rs` runs the built binary with a
fake shell sidecar selected through `NILE_PYTHON`/`NILE_TRANSCRIBE`:

- proves the child argv (`--in`, a real `.wav`, `--out-dir`, `--model`,
  `--glossary`, `--language`);
- proves words are stored on the `--asset` clock and the `t1-…` hash is
  printed;
- proves `--diarize` writes the default `analysis/turns-<hash>.jsonl` and
  prints the path;
- proves invalid words are dropped with a count, and a decode with no valid
  words is refused and stores nothing;
- proves an invalid sidecar JSONL is not cached and is retried on the next run;
- proves zero diarization turns are refused and keep the previous turns file;
- proves the default turns are rerun when the audio or diarizer script changes,
  including A→B→A with identical words (B must not be reused by A's marker);
- proves an audio-only `--asset` is refused before the sidecar log exists;
- proves `--audio-group` selects a fixture group, builds one WAV, and refuses
  an unknown id before the sidecar runs;
- proves `--ranges` accepts the catalog time grammar, forwards the normalized
  list to the sidecar, and refuses reversed/malformed values;
- proves the sidecar cache is reused until `--force`;
- proves crashed `.wav-*.tmp`/`.transcribe-*` temps age out under
  `nile cache prune` (unit test in `cmd/transcribe/tests.rs`).

`crates/nle-cli/tests/serve_transcribe.rs` drives the same group/ranges
request through `nile serve --stdio` with the fake sidecar and pins the
`transcribe` reply, the reversed/empty-range `-32602` refusal, and the
unknown-group/relative-path refusals. It also runs a slow sidecar over the
socket and proves a second client's `project.show` answers while `transcribe`
is in flight. The protocol wire form is pinned in
`nle-protocol/tests/wire_transcribe.rs`.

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
  split as `plan_for_armed`/`apply_extend_plan`. The staged JSONL is parsed
  before the rename, so a bad decode cannot become a permanent cache hit.
- **Lenient boundary, strict core:** `filter_words` drops impossible tokens
  with a count at the ASR boundary; `Transcript::validate` stays the strict
  invariant for every writer, and a decode with no survivors is refused.
- **Cache markers are derived:** the default turns marker lives in
  `cache/transcribe`; losing it only costs a rerun and can never make stale
  turns look fresh.
- Times cross the float boundary once, at the sidecar API: milli-second
  rounding, then exact `Rational64`.
