# Python ML sidecars

ML stays outside the Rust dependency graph. An analyzer is an executable child
that speaks nile's analysis sidecar protocol (see `docs/pitfalls/analysis.md`)
or returns external analysis products through `analysis.run`.

Bring these over from the clipgen/course reference as needed:

- ASR / word timings (whisper) -> `analysis.add` transcripts.
- Diarization / speaker turns -> external product or expert state.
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
- Audio liveness/clipping -> `analysis.audio` external product or levels.

Rules:

- The host/child boundary is NDJSON; the parent validates identity and size,
  and a server may only select an allowlisted analyzer key (`NILE_ANALYZER_ALLOW`).
- No orchestration, project writes or ffmpeg in Python; it returns data only.
- No Node/TypeScript runtime. Keep `python/ml` for inference only; `pytest`
  where useful.
