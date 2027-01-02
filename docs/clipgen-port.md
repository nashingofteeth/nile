# Clipgen port handoff

Status: **non-interactive port complete (2026-12-06), active maintenance.**
The clip and course experts live in `experts/` and use
`crates/nle-expert-kit`. This note starts with the current architecture and
the shipped command surface, then keeps the historical protocol handoff for
the foundation the port builds against.

Current architecture:

- `nile` is tool-only: project, sequences, exact time, media, analysis,
  actions, history, intents, jobs/reports, protocol, TUI/CLI/MCP. Experts apply
  their own proposed intents directly; the human reviews/adjusts the timeline
  and leaves notes, and nile renders after review.
- `nle-expert-kit` owns the manifest/capability check, connected context,
  intent drafts, artifact/case stores and the fake server; experts are clients.
- `experts/clip` (binary `clipgen`) and `experts/course` (binary `course`) own
  taste/workflow and write only `experts/<name>/` plus nile analysis state via
  the protocol. Clip mining (`select`), JSONL transcript ingest, the chunk
  cache and selection-driven `plan`/`propose`/`run` are ported; the
  deterministic run picker is the `--no-selection` fallback. `clipgen run` is
  the one-command post-review path (`--propose-only` stops before apply) and
  the expert owns no rendering.
- A plan that derives from a sequence clears every non-base track (overlays
  and programme audio) so the derived duration is the candidate's; with a
  separate audio track it pastes only the candidate's show-clock mic window.
  The plan payload (`clip.plan/8`) names the aspect and audio parts; one
  intent carries the 9:16 primary and the source-aspect alternate. A single base clip normally covers the candidate;
  a window across a cut maps through the camera/mic session clock when the
  mic track starts at zero, else it is a typed refusal—not wrong or silent
  audio.
- Intents live in `.nile/<project-id>/intents/`; proposed intents apply
  directly from expert runs (`--propose-only` stops before apply). Legacy
  approve/skip stay optional/human/local and out of MCP.
- Real-show validation used a 46 min, 8-cam shoot (project supplied at run time,
  `.clipgen` manifest/transcript/selection). Course ingest is ISO/group based;
  the `.drp` switcher edit is optional.

Named shows below are historical validation case studies; every project path
is supplied at run time and no default points at a sample.

Port status:

- `clipgen`: `run` (one-command prompt/selection to applied sequences,
  `--propose-only` optional), `select`, `seed`, `plan`/`propose`, `feedback`,
  `directives`, `corrections`, `visual-score`, `verify`, `subjects`,
  `speakers`, `status`, `audit`, angle judge (fixture/contact-sheet),
  backstops and corrections. No render/deliverable/job ownership.
- `course`: `inventory`, `plan`, `outline`, `steps`, `map-prompts`,
  `merge-hits`, `classify-map`, `map`, `steps-run`, `verify-plan`,
  `verify-score`, `verify-cv`, `verify`, audio scan/verify/coverage,
  `pickups`, `pickup-list`, `materials`, `report`, `note`, transcript.
- Optional QA (`scripts/clip-speaker-media.py`, `course-parity.py`) replays
  checked-in fixtures captured from the verified reference runs; normal runs
  do not execute the reference JS. Reference paths are explicit (no home
  default); regeneration is in `scripts/fixtures/README.md`.
- Real Berry acceptance (2026-12-06): CAM 1/MIC 1 transcribed and diarized
  (`t1-7574e0755e83f0fd`), one 52.458 s clip mined, both aspects rendered and
  checked. YuNet + the 68-landmark model produced face/MAR rows for every
  sampled frame (the centred presenter maps to no left/right seat). The run
  used only nile/clipgen; the old checkout stayed untouched.
- Real Carnation two-person acceptance (2026-12-06): CAM 1/MIC 1,
  `t1-6a175ad957a5a582`, a 43.292 s window in scratch project
  `~/nile-carnation`. The speaker map is speaker_0=right, speaker_1/2=left
  (confidence 1.0); the portrait crop pans on the per-turn hold/ramp keys
  (33 keys, with a short interjection returning to the open turn) while the
  16:9 alternate keeps the source, and both renders pass `cam` with AAC mic
  audio (right at 1.5/6.7/42.9 s, left at 0.5/20 s).
- The interactive reviewer is nile's `m` marker mode, not a clipgen command:
  it follows the playhead and writes sequence-level markers for `clipgen
  feedback` (a bare marker is a traditional edit marker).
- `nile transcribe --asset <video> --audio <file> [--diarize]` owns the ASR
  path: a 16 kHz mono proxy, Python sidecars (`python/ml/transcribe.py`,
  `diarize.py`), words on the video asset clock, `t1-…` transcript storage,
  turns JSONL and `cache/transcribe` reuse. Details: `docs/transcribe.md`.
- `clipgen cv` samples one asset/window through `nile frames`, runs
  `python/ml/visual_cv.py` and writes planner rows plus an optional
  `nile sheet` contact sheet.
- Remaining: `clipgen run` applies selected clips in one process, refreshing
  and rebuilding the next plan after each apply; a stale intent's CAS conflict
  still carries its id for external drivers. The `verify`/`audit` media probes
  are split — crop stability is nile's
  `crop-stable` plan check, the rest stay external
  (`docs/pitfalls/analysis.md`); a mic plan sets the derived sequence to
  `audio_source=tracks` (mix/tracks is a per-sequence setting); transcribe now
  takes `--audio-group`/`--ranges` and has a `transcribe` serve request;
  real-media parity harnesses are opt-in; course `init`/`transcribe` are
  workspace inputs and `--no-steps` is structural (`steps-run`).

Baseline: `main` at `a7a0848` (Berry run, CV recipe and cut-crossing audio) — project
**25** / history **28**, protocol **6**, render report **2**, analysis sidecar
**4**, product **2**, job **1**. Clipgen reference is `e590b41`; the local
checkout is `212d1c6`, and `clipgen/edl.js` is unchanged between them. The
checked-in QA fixtures record `clipgen@212d1c6`. Check
`git log`/`scripts/version-check.sh` before relying on a hash.

## 1. Ground rules

- The port lives **outside** the nile crates: a toolkit/client over the
  protocol, not a second pipeline inside `nle-core`.
- No ML in the Rust dependency graph. A detector is an executable child (see
  `docs/pitfalls/analysis.md`).
- Compatibility is **none by design**. Project/history formats reject old
  files; rebuild them with `./demo.sh`, never migrate in place.
- Do not edit `nile.json` or `.nile/<project-id>/*` while a server/TUI is running.
  Use the protocol, or stop the session and use the CLI. The server is the
  writer; a direct file write can be adopted but cannot be coordinated with
  an in-flight edit.
- One slice, one branch. Work in `.worktrees/<branch>`, iterate with
  `./scripts/check.sh --quick`, run `CHECK_SKIP_INSTALL=1 ./scripts/check.sh`
  before the merge, and merge only after an explicit request. Full
  `scripts/check.sh` on `main` after each merge.
  Start with `git worktree add .worktrees/<slice> -b <slice> main`.
- Read `AGENTS.md` and the relevant `docs/pitfalls/*.md` before touching an
  area. `PLAN.md`, `README.md` and `docs/` move with the code; `AGENTS.md`
  needs approval.

## 2. Current formats and versions

| Contract | Version |
|---|---|
| `nile.json` / project | **38** |
| Undo sidecar | **41** |
| JSON-RPC protocol (`nle-protocol`) | **6** |
| Analysis sidecar (NDJSON, host↔analyzer) | **4** |
| Packed sample format | **2** |
| Analyzer product (`a1-…`) | **2** |
| Job record | **2** |
| Render report | **4** |

The project file is `nile.json` (or the directory default in
`.nile/config.json`); state and caches live under `.nile/<project-id>/`:
`history.json`, `clipboard.json`, `analysis/{transcripts,products}`,
`jobs/<id>/`, `cache/`. The playhead is `Project.playhead`; it is session
state, not an edit.

## 3. Starting and speaking to a server

```sh
nile serve                 # per-project Unix socket
nile serve --stdio         # line-oriented pipes (tests, embedded clients)
nile show --json           # a read without the server
```

The socket is `.nile/<project-id>/session.sock`; `serve.lock` is the single-writer
lock. A TUI started with `nile edit` attaches to a live server instead of
opening a second writer; without one it takes the same lock. One project can
have one server, and a standalone TUI or `nile mcp` excludes a second writer.

The wire is JSON-RPC 2.0, one line per message, no shell. `hello` returns the
`PROTOCOL_VERSION`, project version, live revision, undo depth, active
sequence and the served method names. Use the typed `nle_protocol::Client`
instead of hand-written JSON; it also enforces the response/event contract.

Rough client setup:

```rust
let stream = std::os::unix::net::UnixStream::connect(socket)?;
let read = std::io::BufReader::new(stream.try_clone()?);
let write = std::io::BufWriter::new(stream);
let mut client = nle_protocol::Client::new(read, write);

let hello = client.hello()?;
let project = client.show()?;
let mut revision = hello.revision;
```

Mutations take `base_revision` (CAS). Refresh the revision from
`hello`/`project.show` or from a `project.changed` event after every write. A
stale revision is a typed conflict (`-32001`); do not retry by guessing.
Reads do not need CAS.

### Method map

| Area | Methods |
|---|---|
| Project/read | `hello`, `project.show`, `timeline.edl`, `playhead.set` |
| Edit | `action.preview`, `action.apply`, `undo`, `redo` |
| Sequences | `sequence.list`, `sequence.use`, `sequence.add`, `sequence.derive`, `sequence.regenerate`, `sequence.audio`, `sequence.preset`, `sequence.fit`, `sequence.audio_source` |
| Media | `media.list`, `media.add` (removal is the `AssetRm` action) |
| Annotations/checks | `annotation.list`, `annotation.check` |
| History | `history.list` (per-sequence undo/redo, actor + timestamp) |
| Analysis | `analysis.add`, `analysis.detect`, `analysis.audio`, `analysis.run`, `analysis.list`, `analysis.get` |
| Jobs | `job.submit|list|get|cancel|remove|prune` (optional batch on submit/prune; `nile job batch` loops submits) |

`action.apply` takes a list of catalog actions and is one undo step. The
`Action` enum (`crates/nle-core/src/action/mod.rs`) is the edit API and the
wire DTO. Do not add a parallel action request type. `sample_actions()` covers
every slot; `nle-protocol/tests/wire_catalog.rs` checks the wire forms.

Tracks are **1-based** in the CLI/TUI spellings (`--track 1`, `<N>t`), but
`Action` tracks and `timeline.edl --track` are **0-based** indices. Frames are
0-based everywhere; times are exact rational strings (`"30000/1001"`), never
floats on the wire.

## 4. Events and jobs

The server queues `project.changed`, `playhead`, `sequence.changed`,
`job.progress` and `job.changed` notifications. `nile serve` now **pushes job
events** to every live connection through a bounded per-connection writer;
request-path events still ride the reply and are drained per call. `nile job
watch` follows the push stream; a client that needs an event after a non-job
call should still drain with `Client::next_event`/`drain_buffered_events`
rather than block on an unsolicited notification.

A job submit takes `{base_revision, output, sequence, export, batch?}`, snapshots the
project, and returns a durable record; an optional validated batch id groups jobs,
survives in `job.json`, and is listed/filtered by `job ls`. Output must be absolute.
Rendering is one job at a time, FIFO; queued cancels, running kills its child,
terminal jobs can be removed/pruned, and `job prune` accepts the same batch filter.
`JobExport` is narrow (`preset`, optional `crf`, optional encoder preset); engine,
chunk workers and chunk cache are not job fields; the report path is on the record.

## 5. Port map

| Clipgen concern | nile surface today | Status / gap |
|---|---|---|
| Live-show ingest | `nile import-atem`; CLI `nile import`, `import-edl`, `import-otio`; protocol `media.add` | ATEM JSON-lines is native (parts, source groups, optional manifest/audio). EDL/OTIO remain CLI-only; protocol only pools already-known files. Append and audio-only EDL are landed. |
| Multi-cam/media groups | Model `MediaGroup`, import `--group`, time maps | Ready; group parts are logical recordings, not duplicate assets. |
| Transcript mining | Protocol `analysis.add {asset, words}`; `t1-…` store | Ready. Words are exact source seconds; server validates asset/duration. |
| Subject/CV mining | `analysis.detect` / CLI `nile analysis detect`; `a1-…` product | Ready over the protocol. A served client names an allowlisted analyzer key (`NILE_ANALYZER_ALLOW`, `bundled` default), never a path. |
| Audio mining | `analysis.audio` / CLI `nile analysis analyze-audio`; `audio_levels` product | Ready over the protocol; the same allowlist applies. |
| External expert analysis | Protocol `analysis.run`; `external` product (`schema` + opaque `data`) | Ready. An allowlisted analyzer advertises its own task, writes the product, and nile stores it uninterpreted; `analysis.list` carries the schema and `analysis.get` the payload. |
| Frame evidence | CLI `nile frames --asset N --out DIR` or `--file FILE`; numbered PPM + JSON manifest | Ready (CLI only, deliberately no wire method). Cache-backed, capped at 1000 frames / 256 MiB (the sampler ceiling). `--file` samples a rendered export without pooling it. |
| Angle/crop planning | Sequences, `sequence derive`, `sequence regenerate`, `AddEffect` crop/scale/offset/matte/image-matte/eq/lut with optional keyframes/easing, undo | Snapshot derive and regeneration exist; a 9x16/crop preset policy stays in the toolkit. |
| Cases/expectations | Catalog actions `AnnotationAddAt` with an `AnnotationKind::Expectation`; `annotation.check` | Ready. `subject-in-frame` is source-product based; `words-complete` uses a transcript. |
| Verification | `annotation.check` returns `CheckReport` (pass/fail/unverifiable); `nile report` | Ready. Check does not write. |
| Review/provenance | History actors/labels, annotation status/resolve; nile's `m` marker mode | History/provenance is in the model; marker mode supplies the interactive review and writes annotations. |
| Batch rendering | `nile job batch --output-dir DIR [--batch ID]`; loop `job.submit` | CLI batch records one generated/explicit batch id on every job; `job ls/cancel/prune --batch` address or name the group and partial failures include it. No separate batch wire call; queue is one-at-a-time. |

## 6. Remaining gaps after the port

1. **No local-model transport.** `opencode run` is the only model boundary;
   nile keeps no HTTP stack, and there is no planned local transport.
2. **Batch runs replan per clip.** Each clip applies against its own fresh
   base revision; `clipgen run` refreshes and rebuilds the next plan after
   apply, and the CAS conflict names the stale intent for other drivers.
3. **Media probes are split by owner.** Crop stability is nile's in-tree
   `crop-stable` check on the authored plan. `verify` still scores supplied CV
   frames and `audit` checks the plan; duplicate-frame, pumping and
   rendered-vs-source scans stay external because they sample the rendered
   file (`docs/pitfalls/analysis.md`).
4. **Angle/crop policy is toolkit-side.** `sequence derive` snapshots a
   sequence and `sequence regenerate` refreshes it (recorded fps/video/preset,
   manual-edit gate); neither applies a 9x16/crop preset. Decide the policy and
   compile it to effects/actions in the toolkit. Do not build a parallel
   timeline.
2. **Analysis is over the wire; the consumer set is not.** `analysis.detect` /
   `analysis.audio` / `analysis.run` run under a startup allowlist, and
   `analysis.list|get` expose stored records. The existing checks
   (`subject-in-frame`, `work-in-frame`, `words-complete`) consume
   products/transcripts; new consumers (review, selection) belong in the
   toolkit.
3. **ATEM `.drp` logs are native; Resolve project `.drp` archives stay
   external.** Blackmagic ATEM live-edit `.drp` switcher logs use the same
   JSON-lines format as `nile import-atem` (`videoMode`/`sources`/
   `mixEffectBlocks`) and can be passed directly. Genuine Resolve project
   `.drp`/`.drt` files remain toolkit-side: convert them in Resolve to OTIO
   or EDL plus `--group`, then use nile's importer. In the other direction,
   `nile export-otio` writes a Resolve-compatible OTIO timeline (Resolve
   18.5+ native import); keep Resolve project-archive parsing external while
   the timeline handoff lives in nile.
4. **Chunked cancellation.** Jobs deliberately exclude the parallel knob; a
   job renders one cancellable graph. Do not promise chunked cancellation
   through the job API without a scheduler redesign.

## 7. Plan/case ownership

nile owns the editable project and the deliverables: sequences, effects,
notes/markers, expectations and checks, history/provenance, render reports and
analysis products/transcripts.

The toolkit owns planning: selection/candidates, prompts, judge records, edit
plans and corrections (compiled into nile actions/effects), the case registry
(`open`/`addressed`/`unresolved`/`dismissed`) and evidence frames. The human
review surface is nile's `m` marker mode and timeline adjustments; rendering
stays in nile after review.

Status mapping: `open` ↔ an open annotation; `addressed` ↔ a passing check
acknowledged in the toolkit; `unresolved` ↔ an open note/expectation;
`dismissed` ↔ the annotation removed or resolved. `nle-core` has no
`PlanSpan`/`CropPlan`/`AnglePlan`/`Directive` kinds — do not add clipgen
concepts to the model.

## 8. The first vertical case (historical)

Use the checked-in 2-cam fixture, not a real show:

1. Start `nile serve` on a rebuilt demo/fixture project.
2. `hello` / `project.show`; note the revision.
3. `media.add` the fixture assets (or use the fixture project already pooled).
4. `analysis.add` a known transcript.
5. Call `analysis.detect` for a known colour label (or use the CLI on the
   server host); keep the `a1-…` hash. `analysis.list`/`analysis.get` prove
   the store read path.
6. `action.apply` an `AnnotationAddAt` with a `subject-in-frame` (or
   `words-complete`) expectation.
7. `job.submit` an export; poll `job.get` until terminal; load the report.
8. `annotation.check` with the report; assert the summary and the detail.
9. Repeat from a fresh project in a test, not just a manual run.

This proves ingest → analysis product → expectation → render → report → check
without changing `nle-core`. Add the case as an integration test in the
toolkit repo; nile’s `crates/nle-cli/tests/behaviour_*.rs` targets already show the
fixture/CLI patterns.

## 9. Invariants that bite a client

- **Frames are 0-based; a `dur` timeline is `[0, dur)`.** The last position is
  `dur - 1/fps`. Edit-path frame→seconds conversions use
  `checked_frames_to_seconds`; a client computes its own conversions at its
  peril.
- **Exact rationals everywhere on the model/wire.** Send `"30000/1001"`, not
  `29.97`; floats only at ffmpeg/IPC boundaries.
- **Source ↔ timeline crosses through `source_time`/`offset_of_source`.**
  A `Clip` wraps them as `source_at`/`timeline_offset_of`; edits take the
  checked_source_span delta. Speed is a rational rate, and a retime ripples.
- **The base video track is the master sequence.** Length-changing edits there
  shift the same span on every other synced track (a non-base track can set
  `"sync": false`); overlay/audio edits stay local.
- **Transitions are opaque, video-only and own their sides.** A trim beside a
  blend moves the blend; deleting a side removes it. Do not treat a blend as a
  clip for source mapping.
- **A track is a sequence of clips and gaps.** Appends past the end are one
  trailing gap; do not invent two adjacent gaps. Track numbers are 1-based in
  CLI spellings.
- **Every write path clamps clips to media.** `Document::save` and
  `History::apply` enforce it; bypassing `Document` can read past EOF.
- **Project/history versions do not migrate silently.** `nile project migrate`
  rewrites v25 point markers and v28 effect keys to v38, plus v29/v30/v31/v32/v33/v34/v35/v36/v37
  version-only/eq-colour/owner/adjustment/link/matte/image-matte/matte-options/nested files, and backs up/resets a pre-v41 history sidecar;
  other old local state is rejected with a clear version error, never partially
  read, and must be rebuilt.
- **Analysis products are content-addressed and self-describing.** A product
  records its sample grid/signature and analyzer identity; stale sources are
  unverifiable, offline sources stay readable. Cache is disposable;
  `analysis/products/` is state and is never swept.

## 10. Files and docs to read first

| Read | Why |
|---|---|
| `AGENTS.md` | Always-on project rules and invariants |
| `docs/pitfalls/protocol.md` | Wire methods, CAS, events, jobs, budgets |
| `docs/pitfalls/analysis.md` | Sampling, products, sidecar, `detect`, audio levels |
| `docs/pitfalls/annotations.md` | Expectation checks and report evaluation |
| `docs/pitfalls/render-report.md` | Output→source frame map |
| `docs/pitfalls/sequences.md` | Multiple sequences and history |
| `crates/nle-protocol/src/call/mod.rs` | The one `wire_catalog!` method list |
| `crates/nle-protocol/src/transport/mod.rs` | Typed `Client` helpers |
| `crates/nle-core/src/action/mod.rs` | Catalog actions and `sample_actions()` |
| `crates/nle-cli/src/serve/`, `jobs/` | Socket/lock, RPC handlers, job queue |
| `crates/nle-cli/tests/behaviour_*.rs` | Fixture-backed end-to-end patterns |

## 11. Settled handoff questions

1. **Detector host.** Analyzers run as executable children named by an
   allowlist key (`NILE_ANALYZER_ALLOW`); the clip/course CV sidecars are
   external Python, not a Rust dependency.
2. **Crop/9x16 policy.** It is toolkit-side: `sequence derive` plus
   `AddEffect` crop/scale/offset/matte/image-matte/eq/lut and keyed effects; no preset in `nle-core`.
3. **Polling.** `nile job watch`/`job batch` and the job wire calls are
   enough; the wire has no batch submit by design.
4. **Writers.** One writer per project: `nile serve` owns socket/lock; the
   CLI takes the shell hand-off when no server is live.

Compile plans and cases into nile actions/effects; do not build a parallel
timeline in the toolkit.
