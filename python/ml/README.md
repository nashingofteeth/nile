# Python ML sidecars

ML stays outside the Rust dependency graph. An analyzer is an executable child
that speaks nile's analysis sidecar protocol (see `docs/pitfalls/analysis.md`)
or returns external analysis products through `analysis.run`. Transcription and
diarization are a different contract: nile extracts a WAV, runs a script with
an explicit argv, and reads its JSONL files.

## Transcription and diarization

`transcribe.py` (mlx-whisper) and `diarize.py` (NVIDIA Nemotron via
transformers) back `nile transcribe`. They are ports of the clipgen reference
sidecars; the decoders are intentionally unchanged:

- chunked whisper (one bad music/silent window cannot poison the next),
- cuts at the quietest 0.1 s point near each chunk target,
- word timestamps in `transcript.jsonl` plus a human `transcript.srt`,
- an optional glossary as the initial prompt and an optional language code,
- optional `--ranges "0:722,722:5556"` camera-covered windows; `nile
  transcribe --ranges` parses the action catalog's time grammar and forwards
  the normalized list.

`diarize.py` writes one JSON object per line:
`{"start":s,"end":e,"speaker":"speaker_0"}`.

### Install

Apple Silicon is required for `mlx-whisper`. Use a virtualenv; nothing here is
linked into the `nile` binary.

```sh
python3 -m venv .venv
. .venv/bin/activate
python -m pip install -r python/ml/requirements.txt
```

`soxr` is required by `transformers`' audio loader for diarization; it is in
`requirements.txt`. If the released `transformers` does not yet know the
`nemotron3_diarization` architecture, install it from source:

```sh
python -m pip install git+https://github.com/huggingface/transformers.git
```

### Run the sidecars directly

```sh
# 16 kHz mono is what whisper and Nemotron expect.
ffmpeg -y -i mic.wav -ac 1 -ar 16000 /tmp/mic16k.wav

python3 python/ml/transcribe.py \
  --in /tmp/mic16k.wav --out-dir /tmp/transcribe \
  --model mlx-community/whisper-large-v3-turbo \
  --glossary "DMC, pinking shears, French knot" --language en

python3 python/ml/diarize.py --in /tmp/mic16k.wav --out /tmp/turns.jsonl
```

Outputs: `/tmp/transcribe/transcript.jsonl` (segments with nested `words`),
`/tmp/transcribe/transcript.srt`, and `/tmp/turns.jsonl`. Pass `--chunk-s` to
change the ~10-minute chunk target; the default model is the turbo repo above.

### Through nile

```sh
nile transcribe --asset 3 --audio mic.wav
nile transcribe --asset 3 --audio mic.wav --diarize
nile transcribe --asset 3 --audio mic.wav --diarize --diarization-out turns.jsonl
```

- `--asset` is the pooled **video** whose clock and duration the words use
  (the clip expert mines that asset). An audio-only asset is refused; the mic
  file belongs in `--audio`. `--audio` may be the same video file.
- The transcript is stored in nile's content-addressed store and the command
  prints its `t1-…` hash.
- `--diarize` runs the diarizer on the same 16 kHz WAV. The default output is
  `.nile/<project-id>/analysis/turns-<hash>.jsonl` (the transcript's hash); the path
  is printed after the hash. `--diarization-out` overrides it.
- `--model`, `--glossary` and `--language` are passed to whisper. The default
  model is `mlx-community/whisper-large-v3-turbo`.
- The 16 kHz proxy and the sidecar JSONL are cached under
  `.nile/<project-id>/cache/transcribe/`, keyed by the audio, model, glossary,
  language and sidecar file. Use `--force` to re-extract and re-run.
- `nile cache prune` sweeps the transcribe work cache with the other caches;
  transcripts and turns under `analysis/` are state and are never pruned.

### Environment overrides

| Variable | Meaning |
|---|---|
| `NILE_PYTHON` | Python interpreter (default `python3`) |
| `NILE_TRANSCRIBE` | absolute path to `transcribe.py` |
| `NILE_DIARIZE` | absolute path to `diarize.py` |
| `NILE_PYTHON_ML` | directory holding both scripts |

Without an override, nile looks beside the executable and in the checkout's
`python/ml`, then the working directory. It never resolves a script from
`PATH`. A missing interpreter, missing dependency, unavailable model or missing
audio is reported as an actionable error before/around the child run; a Python
traceback stays visible because the child's stderr is inherited.

## Other sidecars

- Frame CV (faces, MAR, luma/motion/activity/vivid) -> `analysis.run` external
  product; `nile frames` provides PPM evidence/contact sheets.
  `visual_cv.py` is the course verifier's sparse sidecar: luma and temporal
  motion with the stdlib, optional OpenCV face boxes (YuNet when
  `--face-model` names an ONNX model, else Haar when OpenCV exposes
  `CascadeClassifier`), and a PPM contact sheet. YuNet rows carry a gaze
  `yaw`; with `face_landmarker_68.onnx` beside the face model (or beside the
  script, or `--landmark-model FILE` plus `onnxruntime`) each face also
  carries a mouth-aspect `mar`, the speaker-side signal `clipgen speakers`
  consumes. When the frames directory has `nile frames`' `manifest.json`, rows
  also carry the source time `t`.
  It reports `facesAvailable`/`mouthAvailable: false` rather than zeros when
  the detector or landmark model is unavailable.
  Optional backend: `python -m pip install -r python/ml/requirements-cv.txt`
  (`opencv-python-headless` + `onnxruntime`). Put
  `face_detection_yunet_2023mar.onnx` (OpenCV Zoo) and
  `face_landmarker_68.onnx` beside the script or pass `--face-model` /
  `--landmark-model`; `clipgen cv` forwards both.
- Audio liveness/clipping -> `analysis.audio` external product or levels.

Rules:

- The host/child boundary is NDJSON for analyzers; transcription/diarization
  return files (JSONL/SRT) and never receive a project path.
- No orchestration, project writes or ffmpeg in Python; it returns data only.
  The one exception is that nile's ffmpeg wrapper writes the 16 kHz proxy
  before the sidecar runs.
- No Node/TypeScript runtime. Keep `python/ml` for inference only; `pytest`
  where useful.
