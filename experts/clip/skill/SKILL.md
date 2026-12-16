# Clip expert

The clip expert turns a show transcript into reviewable social clips. Selection
is model-driven (`clipgen select`) and falls back to a deterministic run picker
for `plan`/`propose`; speaker-aware crops, angle cuts, feedback corrections,
verification, audit, deliverables and the fixture-backed parity harnesses are
ported. The interactive reviewer is nile's `m` marker mode (or `:markers`).

## What it owns

- **Mining** (`clipgen select`): derive whisper-style lines from stored words,
  annotate silence, split into overlapping chunks, and ask a miner
  (`opencode run`, or a recorded fixture) for candidates. Normalize each one to
  sentence edges and a phrase-boundary end, gate by duration and its own quote,
  gate by duration/quote, and ask a reviewer to rank/veto a pool larger than
  `--max-clips` (cached under `cache/review/`; a failure is reported in
  `review_error` and the pool is kept). Then cap and write
  `selections/selection.json`; a failed chunk is reported in `failed_chunks`.
  The selection is never pre-approved; `plan`/`propose` read its first
  single-span clip, refuse changed media metadata/transcript or a
  composite-only selection, and clamp the window to the asset.
- **Deterministic fallback** (`clipgen plan`/`propose --no-selection`): read the stored
  transcripts, group words into contiguous runs, and pick the longest run
  (ties: earlier start, lower asset id). Pad the run and clamp it to the pooled
  media; a window shorter than one whole frame on the target sequence is
  skipped.
- **Feedback** (`clipgen feedback`): convert note/marker annotations to cases,
  categorise the text, reopen a case within 250 ms, and mark annotation-owned
  cases addressed when the note is resolved; never overwrite a human dismissal.
- **CV evidence** (`clipgen cv`): sample one pooled video window with `nile
  frames`, run `python/ml/visual_cv.py --frames-dir` (OpenCV YuNet, else Haar;
  an explicit `--face-model` must load), and write the per-frame rows the
  planner reads (`--frames`, and the same rows feed `subjects`/`speakers`).
  Rows carry `luma3` and `vivid`; `--crop-analysis HASH` adds `subject` rows
  from a fresh subject-box product. `--sheet` tiles a contact sheet through
  `nile sheet`. A sidecar that reports
  `facesAvailable:false` is refused unless `--allow-no-faces`; scratch PPMs
  are removed unless `--keep-frames`/`--frames-dir` names a home for them.
  `--cv-script`/`CLIPGEN_CV_SCRIPT` and `--python`/`CLIPGEN_PYTHON` pin the
  sidecar, `NILE_BIN` (or `--nile`) the engine.
- **Crop**: the default is a centre 9:16 crop. `--crop-analysis HASH` reads a
  fresh `subject_boxes` product for this asset, votes per half second and
  emits smoothstep keyed pans clamped to the window and frame grid; no faces
  keep the centre. The plan emits the canvas-space `Crop` window plus fit-aware
  `Offset`/`Scale` placement (identity placement omitted) so the window fills
  the sequence fit; wrong-kind/asset/stale products are refused.
- **Angles**: `--angles` uses the base program clip containing the selection
  as the sync origin and alternates pool cameras every `--angle-hold` seconds;
  a media-group part pins the session when present, and a group-less project
  uses every covering pooled camera. A window outside one 1× base clip, or
  fewer than two usable cameras, keeps the single selected angle.
- **Preflight**: the sequence the intent reads must already have a frame rate
  for export, from a base clip added with `nile add` (or an import), a pool
  paste of a video clip (the engine adopts the inserted clip's asset rate), or
  an explicit sequence fps (`nile sequence add NAME --fps RATE`, then
  `nile sequence use ID`). An audio-only insert still leaves it unset.
  `plan`/`propose` check the active sequence because they derive from it;
  `deliver` checks the approved intent's own source sequence, which may not be
  active. All refuse with `NoBaseRate` ("the sequence has no frame rate; paste
  a video clip or set its fps explicitly") before the intent is proposed or
  applied. Without a rate the export fails with the engine's "add a clip
  first".
- **Compilation**: derive a 9:16 `cover` sequence from the active sequence,
  clear the base video track (the master sequence ripples the other tracks),
  then paste one selected clip or one clip per angle span, each with its own
  9:16 crop, and attach one `cam` expectation to the first. Every edit is a
  catalog `Action`; the expert builds no parallel timeline.
- **Delivery** (`clipgen deliver`): apply an intent the human gate already
  approved, submit a preview export job per aspect, wait for each report, run
  `annotation.check`, and write the portrait `reports/intent-<id>.json` plus
  the landscape `reports/intent-<id>-16x9.json` through the artifact store.
  Deliverables are `deliverables/intent-<id>-9x16.mp4` and
  `deliverables/intent-<id>-16x9.mp4`.
- **Cases/artifacts**: the kit's stores under the project's `experts/clip/`
  workspace. The expert writes nothing outside that workspace; nile owns
  `nile.json`, `.nile/` and the intent store.

## What it deliberately does not do

- No approve, skip or reject. The kit has no such API. A human runs
  `nile intent approve ID` (or a policy skip) between `propose` and `deliver`.
- No speech-to-text, subject detection or crop policy search. `select` calls a
  text model through `opencode run`; the miner does not see frames.
- No media ingest. Use nile's importer for the checked-in 2-cam fixture; a
  transcript can be ingested with `seed --jsonl`.
- The reviewer does not invent clips: it only ranks/vetoes the miner's pool,
  and only the first 30 candidates are eligible.

## Loop on the fixture

```sh
# 1. Bootstrap the checked-in 2-cam cut (media is generated by the tests).
nile --project nile.json import-edl fixtures/show.edl --media .

# 2. Store the checked-in transcript for cam_a.
clipgen seed --project . --transcript experts/clip/fixtures/transcript.json

# 2b. Or ingest a real clipgen transcript for the asset its times belong to.
clipgen seed --project . --jsonl /show/.clipgen/transcript.jsonl --asset cam_a.mp4

# 3. Mine a reviewable selection (model call; records nothing in the project).
clipgen select --project . --asset cam_a.mp4 --prompt "best self-contained tips"

# 3b. CV evidence for a window (rows for --frames/subjects/speakers).
clipgen cv --project . --asset cam_a.mp4 --start 0 --duration 6 --fps 2 \
  --out cv/frames.json --cam 1
#    Paths are workspace-relative; the planner reads experts/clip/cv/frames.json.

# 4. Propose; the expert only proposes. It plans from the selection above.
clipgen propose --project .
#    Add --selection PATH for a non-default selection, or --no-selection to
#    use the deterministic run picker instead.

# 5. Human gate (separate command, separate process).
nile --project nile.json intent approve 1

# 6. Apply through the kit, export, check, report, undo.
clipgen deliver --project . --intent 1
nile --project nile.json undo   # the active (primary) aspect's batch
```

Invalid transcript words (`end <= start` or outside the asset) are filtered
with a warning before `analysis.add` (real ASR output often contains a few).
`clipgen select --miner fixture --miner-fixture FILE` replays a recorded reply
set; `--no-cache` forces a fresh model call.

`NILE_BIN` selects the server binary; without it the caller's `nile` on `PATH`
is used. If the server's `hello` lacks a required expert method, the kit names
the method and says the binary is probably old — install the current nile or
set `NILE_BIN` to it. `clipgen deliver` puts its output and report under
`<project>/experts/clip/`; a path that would escape is refused.

## Reading the report

`reports/intent-<id>.json` (`clip.report/5`) carries the portrait candidate,
the audio segment composed under the clip, the
intent's base revision, the durable job record (snapshot revision, output and
report paths), and the full `CheckReport`. A failed check is still written:
the report is evidence, not a gate that hides bad renders.

`propose` stores one dual-aspect intent: the 9:16 plan is the primary work,
the source-aspect plan is the alternate. `deliver` renders both (default
`intent-<id>-9x16.mp4` and `intent-<id>-16x9.mp4`) and writes the portrait
report plus `reports/intent-<id>-16x9.json`.

## Next slices

Real-media parity as an explicit gate. Approval stays outside the expert.
