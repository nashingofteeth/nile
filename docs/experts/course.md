# Course expert

`experts/course` (`course-expert`, binary `course`) is the read-only
production case. It uses the kit manifest, capability check and artifact
store, but wraps the typed protocol client itself because the expert needs
`project.show`, `media.list` and the `analysis.*` reads, not the intent
lifecycle.

- The project is **read-only**: no timeline edits, no `nile.json` save, no
  revision bump. Only nile's analysis state changes (`analysis.add` and the
  audio sampler), which the manifest declares `analysis: "read-write"`.
- Inventory reads the pool, groups named `<shoot>/CAM n` and `<shoot>/MIC n`,
  frame evidence from `nile frames` (a camera is dead when every sampled frame
  is near-black), audio levels, and a switcher summary built from
  `nle_core::atem`.
- Mic health covers each part's whole known range: the probed asset duration,
  or the group part's duration when the probe omits one. A source too large
  for one packed `analysis.audio` request is split into contiguous windows
  sized from `nle_core::analysis::MAX_SAMPLE_BYTES` and the asset's own
  rate/channels — the sampler's 48 kHz mono fallback when the probe omits
  either — and the per-window levels are folded into one health answer. The
  long-mic fixtures pin 96 kHz stereo (four windows) and the no-shape fallback
  (one).
- Transcripts are per mic part and go through `analysis.add`; the planner
  reads them back through `analysis.list`/`get`.
- `course outline [--note FILE]` parses the 19-item note catalog (5 tools,
  10 stitches, 4 skills) in bullet order; extra bullets become
  `<section>.extra-N`. It runs without a project.
- `course steps [--note FILE]` reports every item's expected steps: `shown`
  (camera demonstration) or `explained` (spoken is enough), optional inserts,
  step-ownership scope and pickup briefs.
- `course excerpts --transcript FILE [--hits FILE] [--note FILE] [--item ID]
  [--max-chars N]` builds bounded, budgeted transcript excerpts (hit windows
  first, then step-keyword windows) and the per-item step prompt. The
  transcript is a map of shoot name to `{start,end,text}` lines; hits are
  `{shoot,start,end?,kind?,confidence?,item?}` and a shared file is filtered by
  `item`. It runs without a project.
- `course verdicts --item ID --transcript FILE --verdicts FILE [--note FILE]`
  sanitises a model answer: one strongest verdict per catalog step, shoot
  headers normalized, ungrounded shown/explained/deferred/dropped claims
  downgraded to absent, missed steps absent/unassessed. `classify_steps`
  derives `covered|partial|missing|decision`, separate inserts, deferred steps,
  evidence and human reasons. The live model call is still an external step.
- `course classify --item ID --evidence FILE [--note FILE] [--transcript FILE
  --verdicts FILE] [--visual FILE]` ports the chunk-level transcript
  classification: missing/talk-only/covered, delivery clarity and flags, and
  editorial-cut filtering. `apply_steps` replaces that status with the step
  result, keeps a re-record only on the cited take, and `apply_visual` can
  mark black footage unusable or flag frozen work cams for a sheet check.
- `course map-prompts --shoot NAME --transcript FILE [--note FILE]
  [--max-chars N] [--overlap N]` splits one shoot into overlapping,
  segment-aligned chunks and builds the fixed outline-mapping prompt for each:
  absolute-time rules, the 19-item catalog, hit/signal schema and chunk header.
  It runs without a project. The model call itself remains external.
- `course merge-hits --shoot NAME --answers FILE [--note FILE] [--duration N]
  [--cap N] [--signal-cap N]` validates per-chunk model answers and merges them:
  known ids, non-empty quotes, strong-keyword grounding, absolute/plausible
  times (one unambiguous chunk-relative shift), crew directions marked
  `pickup-signal`, overlap dedupe, relevance caps (`--cap`, default 8) and
  chronological output.
- `course classify-map --shoot NAME --answers FILE [--note FILE]
  [--duration N] [--cap N] [--signal-cap N] [--visuals FILE] [--transcript
  FILE --verdicts FILE]` merges the answers, attaches nearby global signals to
  each item's hits, and classifies every outline item (speech, delivery, flags,
  reasons). With `--verdicts` (a map of item id to its step answer) and a
  transcript, the grounded step pass runs first and overrides the transcript
  status; the visual pass runs last. It emits the per-item coverage map, status
  counts, merged hits/signals, steps and optional visual verdicts. `--visuals`
  is a map of item id to visual, or a verify document whose
  `items.<id>.visual` is used. It runs without a project.
- `course map --shoot NAME --transcript FILE [--note FILE] [--duration N]
  [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID]
  [--timeout N] [--concurrency N] [--dry-run] [--no-cache]` runs the
  outline-mapping model end to end: chunk the transcript, call `opencode run`
  once per uncached prompt, merge
  the answers, classify every item and emit the coverage map plus cache/error
  counts. The cache key is the prompt hash and defaults to
  `experts/course/cache/map`; `--miner fixture` replays answers offline.
  `--no-cache` neither reads nor writes the cache, and a cache write failure is
  a warning rather than a lost answer. The child runs `opencode run --format
  json --agent general`, so plan-mode chatter cannot replace the JSON (the
  calls create visible `opencode` sessions; `--archived` is not passed, matching
  clipgen); a fake `opencode` script covers the NDJSON transport in tests.
  `--concurrency N` (default 1, unlike clipgen's 3; pass 3 for parity) runs
  up to N uncached model calls at once
  through worker copies of the miner; cache reads/writes and the merged output
  stay in chunk order. The reference's `--no-steps` is structural here: `map`
  never runs the step pass, which is `steps-run`. It runs without a project.
- `course steps-run --coverage FILE --transcript FILE [--note FILE]
  [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID]
  [--timeout N] [--max-chars N] [--concurrency N] [--dry-run] [--no-cache]`
  runs the per-item step judge over excerpts from every take, applies grounded
  verdicts to an existing coverage map and recomputes counts.
  `--concurrency N` (default 1) runs uncached item calls through worker miners
  while verdicts merge in item order; a failure retries once. The cache defaults to
  `experts/course/cache/steps`; failures are reported in `stepErrors` and do not
  hide the other items. In fixture mode, answers follow outline item order.
  The live child pins `--agent general` like the map runner. It runs without a
  project.
- `course verify-plan --coverage FILE [--durations FILE] [--pad N] [--max N]`
  selects at most `--max` (default 2) sampling windows per item: shown steps
  first, then the strongest demo/teach/mention hits, avoiding a second window
  within 60 s on the same shoot, padded and merged. `--durations` is a flat
  `{shoot: seconds}` map (not the inventory document) and clamps windows to the
  media end; the printed signature is stable while the windows are. The
  library also ports `score_evidence` for the live/static/black verdict over
  sampled frames. Frame extraction is `nile frames`; `course verify-cv` runs
  the CV sidecar and contact-sheet writer.
- `course verify-score --frames FILE [--face-cam N] [--work-cams C1,C2]
  [--min-luma N] [--motion-min N]` scores sampled frame metrics into
  live/static/unusable/unknown, motion/black/face shares and per-camera counts.
  Rows are `{cam,luma,faces:[{x}],activity:{mag}}`; null/malformed rows are
  ignored. Defaults are face CAM 1, work CAM 2/3, min luma 40, motion 50000. It
  runs without a project.
- `course verify --nile-project FILE --inventory FILE --coverage FILE --out DIR
  [--verify FILE] [--force] [--pad N] [--max N] [--nile BIN] [--fps RATE] [--width N] [--height N]
  [--face-cam N] [--work-cams C1,C2] [--min-luma N] [--motion-min N]
  [--python BIN] [--script FILE] [--face-model FILE] [--timeout N]` chooses
  each item's windows, extracts them through `nile frames`, scores them with
  `visual_cv.py`, writes PPM evidence and a contact sheet under `--out`, and
  applies the visual result to coverage. It prints updated items/counts plus a
  `verify` document and per-item errors. Reuse the full output (or its
  `verify` map) with `--verify` when the window signature and sampling/score
  options match; the output's `cached` count says how many items were reused.
  `--force` re-extracts. Missing cameras are skipped, and an audio-only part
  in a camera group (a camera wav paired with the video) is not sampled. The sidecar uses YuNet
  when `--face-model` names the ONNX model (or `python/ml/models/
  face_detection_yunet_2023mar.onnx` exists), else Haar when OpenCV exposes
  `CascadeClassifier`, else reports `facesAvailable: false` and a "face
  detection unavailable" note instead of claiming zero faces. An explicit `--face-model` must exist and
  needs a detector backend; a bad path fails the CV call (a per-item error in
  `course verify`, a non-zero exit in `verify-cv`). With
  `face_landmarker_68.onnx` beside the face model (or beside the script, or
  `--landmark-model FILE` when running the sidecar directly) and
  `onnxruntime`, each YuNet face also carries `mar` (inner-lip gap over mouth
  width); the sidecar reports `mouthAvailable`, and `course verify-cv` keeps
  each face's `yaw`/`mar`.
- `course verify-cv --frames-dir DIR [--cam N] [--python BIN] [--script FILE]
  [--face-model FILE] [--sheet FILE] [--timeout N]` runs the Python visual
  sidecar over `nile frames` PPMs and prints the frame rows plus the visual
  score; `--sheet` writes a PPM contact sheet. The bytes after `maxval` must be
  exactly the raster; extra bytes are rejected rather than guessed. Use
  `--cam` for `frame_NNNN.ppm` names whose camera is not in the filename;
  `--face-cam`/`--work-cams`/`--min-luma`/`--motion-min` set the score,
  `--face-model` selects the face detector, and `--timeout` bounds the call.
  Empty evidence scores `unknown` unless a sheet was requested, which fails.
  It runs without a project.
- `course [--project DIR] audio-scan --shoot NAME [--coverage FILE]
  [--window N]` samples the shoot's primary mic through `analysis.audio`,
  maps clipped windows from file time to shoot time, and reports clipped
  seconds, aggregate health and take overlap. With `--coverage` it also emits
  an `audio` map entry for that shoot (the same block `audio-coverage` emits);
  without it the clipping verdict is `unchecked` when clipping was found. It
  needs a nile project.
- `course audio-coverage --coverage FILE --verify FILE` or `course
  audio-coverage --shoot NAME --seconds FILE [--takes FILE | --coverage
  FILE]` turns clipped seconds into clipgen's coverage block: `{audio:
  {shoot: {verdict, seconds, inTakes, note, events, inTakeEvents}}}`. The
  verify form rebuilds every shoot that has `audio.seconds`; the single form
  takes one shoot. It runs without a project.
- `course audio-verify --seconds FILE [--takes FILE | --coverage FILE
  --shoot NAME] [--mean-db N] [--max-db N] [--silent-seconds N]
  [--duration N]` groups clipped seconds into events, marks those overlapping
  lesson takes (supplied or derived from coverage hits/steps), and reports
  clipping plus mic health. `--takes` is `[{item?,title?,start,end}]`; passing
  both `--takes` and `--coverage/--shoot` merges them. `health` is `null` when
  no level flags are supplied. It runs without a project.
- `course note --existing FILE --generated FILE [--begin TEXT] [--end TEXT]`
  merges the generated Markdown into a hand-owned note after dropping its
  leading H1. It replaces only the marked block (or appends one after front
  matter, normalising trailing whitespace on that first append), preserving
  front matter, the human title, preamble and commentary. It prints
  `{created,text}` JSON and writes no files; the caller applies the result.
- `course pickups --coverage FILE [--evidence-prefix TEXT]` turns a
  `classify-map` coverage map (not the `course plan` `coverage.json`) into the
  shoot list: missing/partial/talk-only/unusable pickups, optional
  inserts, narration re-records and decisions listed apart. Entries carry
  setup grouping, P1/P2 priority, minute estimates, briefs, up to three
  evidence items and optional sheet paths. It runs without a project.
- `course materials --coverage FILE [--inventory FILE] [--verify FILE]
  [--audio FILE] [--evidence-prefix TEXT] [--generated-at TEXT]` renders the
  inventory-aware material review: summary, source-material table, what each
  shoot holds, coverage, pickups, decisions, delivery and limits. `--inventory`
  takes `course inventory` output; `--verify` supplies sheet paths; `--audio`
  takes the `audio-coverage`/`audio-scan` map (requires `--inventory`) and
  replaces the inventory mic status with the clipped-second count, the in-take
  count and the total clipping line. It prints `{markdown}` and writes no
  files.
- `course pickup-list --coverage FILE [--evidence-prefix TEXT]` renders the
  pickup synthesis as a Markdown pickup-day sheet: decisions first, batch
  order, grouped checkboxes, briefs, re-record lines and capture notes. Sheet
  links default to the `evidence` prefix. It prints `{markdown}` JSON and
  writes no files.
- `course report --coverage FILE --out DIR [--inventory FILE] [--verify FILE]
  [--audio FILE] [--evidence-prefix TEXT] [--generated-at TEXT]
  [--note FILE]` writes the pair of human documents: `COURSE-MATERIALS.md`
  and `pickup-shoot-list.md` under `--out` (`--audio` requires `--inventory`).
  With `--note`, the materials block is merged into that markdown between the
  clipgen markers, preserving front matter and the human's own text.
  `--out`/`--note` are refused when they resolve to project state, an input,
  the output directory, or either generated document (hard links included).
  It prints the paths and pickup totals.
- `course plan` writes `inventory.json`, `coverage.json`, `pickups.json`,
  `outline.md`, `report.md` and `artifacts.json` under `experts/course/` only.
  The planner is deterministic: no clock, no unordered map iteration.
- `scripts/course-parity.py` is the optional real-material check against the
  clipgen felt-foundations analysis (`CLIPGEN`, `CLIPGEN_ANALYSIS`,
  `NILE_COURSE_BIN`): the outline fields and full step report, the pickup
  sheet, audio clipping per shoot and the materials mic cells/clipping
  summary, and the coverage statuses replayed from the reference hits,
  signals, step evidence and visuals. The steps/audio expectations come from
  checked-in fixtures (`COURSE_STEPS_FIXTURE`/`COURSE_AUDIO_FIXTURE`, both
  versioned; an explicitly named missing fixture is fatal), so the reference
  JS is not executed; it still needs the reference analysis and
  transcripts, so it is run by hand, not by `scripts/check.sh`; a missing
  section artifact (pickup sheet, verify/visuals, audio) skips that section
  and exits 2 unless `--allow-skip` is passed, and `--no-build` reuses the
  binary as-is. The model passes are not replayed (the prompt caches hash
  differently) and delivery `unclearTeach` is excluded because it comes from
  the separate verdicts pass.
- `scripts/course-real-media.py` is the optional end-to-end visual check on a
  real shoot directory (`COURSE_MEDIA`, required): it builds
  or reuses a nile project with `<shoot>/CAM n` groups, runs `course
  inventory`, extracts one item window through `nile frames`, and asserts a
  `live` verdict, a contact sheet and frames. With `COURSE_FACE_MODEL` (and an
  OpenCV-enabled `COURSE_PYTHON`) it also requires a face share of at least
  `COURSE_MIN_FACE_SHARE` (default 0.5) on `COURSE_FACE_CAM` (default 1) with
  `COURSE_WORK_CAMS` (default 2,3); without a model the face check is skipped.
  `COURSE_QA_DIR` keeps the project; `--rebuild` recreates it only when the
  directory carries this harness's marker and is not home, `/`, or inside or
  above the media tree. It runs `cargo build -p nile -p course-expert` first
  (or reuses the binaries with `--no-build`; explicit `NILE_BIN`/
  `NILE_COURSE_BIN` are used as-is). Missing shoot media, camera files,
  ffmpeg or the sidecar exits 2 unless `--allow-skip` is passed; a bad
  explicit Python/binary/model fails with exit 1. It runs by hand, not in
  `scripts/check.sh`.
- The two-shoot fixture (`experts/course/tests/`) pins a mixed multi-part
  camera, a dead camera, a clipped mic, a coverage hole and transcript gaps,
  and asserts the project revision and `nile.json`/`.nile/` sentinels are
  unchanged. A real-project test compares `nile.json` bytes, `hello.revision`
  and `.nile` outside `analysis/`; a symlinked workspace root is refused.
