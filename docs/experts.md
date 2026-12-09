# Experts

An expert is a toolkit over the nile protocol, not a second engine. nile owns
projects, sequences, actions, analysis, jobs and reports; an expert owns taste,
workflow and its own state under `experts/<name>/`.

The shared crate is `crates/nle-expert-kit`: it owns the manifest, the
connected context, intent drafts, and the artifact/case stores. This note
pins the manifest contract and the kit API.

## `expert.json`

Schema `nile.expert/1`. `nile` never reads it; the kit validates it before the
expert starts and refuses a capability mismatch.

```json
{
  "schema": "nile.expert/1",
  "name": "clip",
  "version": "0.1.0",
  "description": "Social clip selection, angle/crop, feedback and delivery",
  "entrypoints": { "cli": "clipgen", "skill": "skill/SKILL.md" },
  "protocol": { "min": 5, "requires": ["intent.*", "action.*", "analysis.*", "job.*"] },
  "permissions": {
    "project": "read-write",
    "analysis": "read-write",
    "render": true,
    "network": ["opencode"],
    "state": "experts/clip"
  },
  "inputs": ["brief", "project", "constraints", "taste"],
  "outputs": ["intents", "artifacts", "cases", "reports", "deliverables"],
  "models": { "miner": "configured", "judge": "configured" },
  "approval": { "default": "required", "skippable": true, "skip_by": ["human", "policy"] },
  "acceptance": ["fixtures/…", "cases/…"],
  "tests": ["cargo test -p clip-expert"]
}
```

`network` names the external model transport (`opencode run`), not a provider;
fixture and offline runs still work. `requires` accepts exact methods or a
`<prefix>.*` wildcard. `state` must be `experts/<name>` or a
subdirectory of it, and stay relative; `entrypoints.skill` must be a
relative path without `..`. `approval.skip_by` accepts only `human`/`policy`.
`protocol.min` is checked against the server's `hello.protocol`, and every
`requires` entry against `hello.methods`.

A missing method is almost always an old `nile` binary. The refusal names the
missing method and says to install the current nile or set `NILE_BIN` to it,
so a stale `PATH` entry does not read as an expert bug.

## Kit API

`nle-expert-kit` is the client side of the contract. It owns no engine and
adds no concepts to `nle-core`; it wraps the typed protocol client and the
expert's own state directory.

```rust
use nle_expert_kit::{ExpertContext, Manifest};

let manifest = Manifest::load("experts/clip/expert.json".as_ref())?;
let mut context = ExpertContext::spawn_stdio(manifest, "/show")?;

let draft = context
    .draft(1, "Cut the opener")
    .brief("keep the best take")
    .action(action)
    .artifact(artifact);
let intent = context.propose(draft)?;   // intent.propose
let preview = context.preview_intent(intent.id)?;
```

### Context

`ExpertContext::connect(manifest, project_root, reader, writer)` wraps an
existing connection; `spawn_stdio` starts `nile serve --stdio` in the project
root (`NILE_BIN` overrides the binary) and kills it on drop;
`from_handler` is the in-process test seam. Construction validates the
manifest, canonicalizes the project root, creates the workspace, performs
`hello`, and refuses a protocol or method mismatch before the expert touches
the project.

The context records `Actor::Agent("<name>/<version>")` as the only provenance
nile sees, tracks the model revision, and exposes `refresh()`/`hello()` to
re-read `hello` after a conflict. `apply_intent` advances the tracked revision
from the reply; `undo` does the same.

Reads the expert needs beside the intents: `show` (`project.show`), `sequences`
(`sequence.list`) and `media` (`media.list`). Analysis state is
`add_transcript`, `analysis`, `analysis_record` and `transcripts`. Delivery is
`annotation_check`, `submit_job` and `job`. All are typed wrappers over the
same client; none add an approval verb. `spawn_stdio_with` takes an explicit
`nile` program so a test can point at the workspace binary without mutating
`NILE_BIN`.

### Intents

`draft(sequence, title)` starts an `IntentDraft` at the current revision;
`brief`, `scope`, `sequence_plan`, `payload`, `actions`/`action`,
`expectations`/`expectation`, `artifacts`/`artifact`, and `base_revision` fill
it in. `propose` adds the manifest identity and calls `intent.propose`.
`intents`, `intent`, `preview_intent`, and `apply_intent` are the rest of the
expert-facing surface.

There is deliberately no approve, skip or reject method. `apply_intent` calls
the server, which refuses an unapproved intent and a stale proposal; a
conflict is typed (`-32001`) and recovery is `refresh` plus a fresh proposal,
never a guessed token. See `docs/pitfalls/intents.md`.

### Artifacts

`ArtifactStore` is rooted at the expert workspace. `put(name, path, bytes)`
writes through one temp-file rename and returns an `ArtifactRef` with the
relative path, byte count, and a stable FNV-1a 64 fingerprint (16 hex digits).
`read` and `verify` use the same checks. Paths must stay relative, may not
contain `..`, and may not escape through a symlinked directory or final file.
`ensure_dir_inside(root, dir)` is the shared parent-creation rule: it proves
the nearest existing ancestor is inside `root` before `create_dir_all`, so a
symlinked parent cannot create directories outside. The clip expert uses it
for its deliverable path.

### Cases

`CaseStore` keeps one JSON file per case under `<workspace>/cases/`:

```text
{id, title, state, data, created, updated}
```

`state` is `open`, `addressed`, `unresolved` or `dismissed`; `data` is opaque
expert JSON. `list` is sorted by id; `add` refuses an existing id and assigns
timestamps; `update` preserves the creation time. Case ids are letters,
digits, `-` and `_`, so the registry uses the same path and atomic-write
rules as artifacts.

### FakeNile

`FakeNile` is an in-process `Handler` with a small intent store and a
revision. It enforces the same two-token CAS and approval gate, and its
`approve` method stands in for the human the expert API cannot impersonate.
Clones share state, so a test can keep a handle to bump the revision or
approve while the context owns another.

## Clip selection

`clipgen select` is the model-driven miner; `plan`/`propose` read its
`selections/selection.json` when present and fall back to the deterministic run
picker only when no selection exists or `--no-selection` is passed.

- The transcript is grouped into whisper-style lines at a 0.8 s pause, then
  annotated with total-second timestamps and `[silence Ns]` marks. Chunks are
  overlapped (10 000/600 by default, overlap capped at half a chunk) so a
  sentence on a boundary is visible to at least one call.
- The miner is `opencode run` with `--format json --title clipgen select
  [--model M] --agent general -- <prompt>`; the prompt tells it not to use
  tools and to answer with `{"clips":[...]}`. The
  reviewer uses the same pinned agent; neither passes `--archived`, so their
  sessions are visible. A chunk's reply is cached
  in the expert workspace under `cache/select/`, keyed by the miner label and
  the exact ask, so a repeated run makes no model call. `--no-cache` bypasses
  it.
- Every raw candidate is snapped to its own line start/end, its end moved to a
  phrase boundary, its moments sorted/deduped and length-gated, then checked
  against its own quote (a decimal-minutes misread scores near zero; a
  composite is checked against its kept moments, not the gap between them).
  `--no-composite` refuses multi-moment output. `finalize` pads only outer
  edges, rechecks the minimum after an asset clamp, drops overlapping
  candidates, caps the list, sorts by time and assigns `clip_01` ids. With
  composites allowed, a composite that overlaps a kept single wins when it
  brings a moment outside that single (the narrative join outranks the single
  it reuses); a composite wholly inside a single is still dropped. A
  composite moment keeps its model end when the containing transcript line is
  more than 10 s away, so a 50 s line cannot swallow the rest of the lesson.
  A selection is never pre-approved.
- A failed chunk is recorded in `failed_chunks` and the others survive; if every
  chunk fails the command errors with each chunk's failure. A partial run is
  still written, so the failure stays visible.
- When the normalized pool is larger than `--max-clips`, a reviewer ranks and
  vetoes the first 30 (`opencode run` or `--reviewer fixture`), rewrites
  reasons, keeps unranked candidates last and falls back to the first two if a
  review vetoes everything; `finalize` still applies the cap, so reviewed
  overflow can backfill a clip it drops. The review is cached under
  `cache/review/` (`--no-cache`
  bypasses both caches). A review failure is recorded in `review_error` and the
  unreviewed pool is kept; the plan brief says `review failed: …`.
  `--reviewer off` skips the pass; the default `auto` reviews an `opencode`
  mine and stays off for a fixture replay.
- `--miner fixture --miner-fixture FILE` replays a recorded
  `{"chunks":[{"clips":[...]}]}` reply set for parity runs and tests;
  `--reviewer fixture --reviewer-fixture FILE` replays `{"ranking":[...]}`.
- `clipgen seed --jsonl FILE --asset NAME` accepts a clipgen
  `transcript.jsonl`; word timings are preferred, and a segment without words
  seeds as one word spanning the segment.
- With `--crop-analysis HASH` (a fresh `subject_boxes` product for this asset
  from `analysis.run`), `plan`/`propose` turn face centres into half-second
  keyed crop pans inside the fixed 9:16 window. The product is checked for
  schema/sampler compatibility, a `face` label, the asset name and its
  size/mtime; a wrong kind, another asset or a stale/offline product is a
  typed error, not a silent centre crop. Too few face frames or a wide
  multi-person spread keeps the centre unless a confident speaker side is
  known (below). Keys use smoothstep, stay in frame and are aligned to the
  sequence frame grid; the plan records the product hash and key count in
  `crop`. Vertical reframing is not ported yet.
- With `--turns FILE` (diarized `start`/`end`/`speaker` rows) and `--frames`
  (faces carrying `mar`; `python/ml/visual_cv.py` emits it when the
  68-landmark model is present, and its `nile frames` manifest supplies each
  row's `t`), `plan`/`propose` build the speaker-to-side map and take the
  side with the most speaking time in the candidate window. Above the
  confidence floor a per-turn timeline pans the window seat by seat: each
  boundary gets a hold key on the outgoing seat and a ramp key that arrives
  on the newcomer's first frame, so the window stays on whoever is talking.
  A short interjection returns to the still-open longer turn when it ends,
  and a run of one seat coalesces; zero-length turns and turns overlapping
  the window by less than 100 ms are ignored, and the longer turn owns a
  shared start. Without a usable turn
  timeline the dominant side still places a static window; when the product
  has no usable faces, the seat for the candidate's `CAM n` places the
  static window. Turns are on the mic/show clock; they map through the
  asset's shared `group_start - file_start` part offset, or a group-less
  program's unique base-clip `clip_start - asset_in` origin. Parts or
  origins that disagree leave the crop unsteered rather than panning to the
  wrong seat. `--subjects FILE` (from `clipgen
  subjects`) supplies the show-level seats; without it they are derived from
  the same `--frames`, so a clip-local sample gives clip-local seats.
  `--speaker-pin SPK=SIDE` (repeatable) pins a side; off-screen/unknown
  speakers and low confidence keep the centre or motion fallback.
  `scripts/clip-speaker-media.py` runs the whole path on a real show clip
  frames (sidecar `mar` -> `clipgen speakers`/`subjects`) and asserts the
  same-window map against a checked-in fixture recorded from the verified
  reference run (keyed by media, clip, fps, stride and the diarization hash);
  no reference JS is executed. A non-default key or changed diarization
  reports the run as unverified and exits 2 unless `--allow-skip`. The
  whole-show reference map is reported, not asserted, because a short window
  can disagree with it.
  The default detector models live beside the sidecar in its `models/`
  directory; explicit env
  paths (binary, models, Python, fixture) fail when missing; bad
  media/models skip unless
  `--allow-skip`.
- With `--angles`, `plan`/`propose` use the base program clip that contains
  the selected window as the sync origin and alternate between the pool's
  cameras every `--angle-hold` seconds (default 8). The window must fit one
  1× base clip. When a media group part exists for the candidate, its session
  offset pins the eligible cameras (off-air parts are extrapolated from their
  own offset); a group-less EDL/OTIO project falls back to every pooled camera
  that covers the window. Each span stays inside its asset. A **composite**
  does not alternate by hold: with one `--judge-sheet` per moment the live
  judge picks each moment's spans; without per-moment sheets each moment is
  walked over the imported program and keeps the camera that was live, with a
  program gap filled by the mined camera. The plan clears the program first,
  pastes the spans in order and
  records them in `angles`; fewer than two usable cameras keeps the single
  angle. This is the deterministic cut slice; visual angle quality is not
  ported yet.
- The selection records the pooled asset id/name, its duration, byte length
  and file mtime, and the transcript's content address. `plan`/`propose` take
  the first clip — a single span or a multi-moment composite — and refuse a
  selection whose media metadata or transcript changed
  (`StaleSelection`/`MissingTranscript`), clamp each moment to the asset, and
  reuse its words. A composite is planned as a splice: its moments are pasted
  back to back on the video track and the mic is cut to the same show-clock
  windows, never the envelope between them. `--selection PATH` reads a non-default
  selection; `--no-selection` forces the deterministic picker, whose
  `--max-gap`/`--max-span`/`--padding` flags say "fallback only".
- `scripts/clip-parity.py` builds the show project (programme clip, CAM
  groups and a PRG group so the programme is an eligible angle), seeds the
  reference transcript, converts clipgen's `selection.json` to the Rust
  selection schema, runs `clipgen plan --selection … --angles`, and asserts
  the chosen candidate's asset/start/end and source scope against the
  reference clip's `approved_window` (`CLIP_MEDIA`, `CLIP_QA_DIR`,
  `CLIP_FPS`, `CLIP_SHOOT`, `CLIP_PROGRAM`, `CLIP_TRANSCRIPT`,
  `CLIP_SELECTION`, `CLIP_REQUIRED_CLIP`, `CLIP_MANIFEST`, `NILE_BIN`,
  `CLIPGEN_BIN`). Camera spans and crop windows are compared against the
  reference clip's applied `segments`: the harness reports camera-time
  overlap and the mean crop-centre difference (the plan's crop x+w/2 against
  the reference `crop_x`). When the show has no assembled `clips/<id>/meta.json`,
  the harness derives the reference spans from the legacy selection's
  `edit_plan`/`crop_windows`, so a selection-only show can be compared; the
  plan must still yield at least two
  contiguous in-window spans. The Rust planner is the deterministic
  alternate-by-asset slice. Missing media exits 2 unless `--allow-skip`;
  `--rebuild` recreates the QA project after the same marker/home/media guard.

- `clipgen visual-score --per-cam FILE` reads clipgen's `visual_cv.py`
  score document (`{"per_cam": {cam: {score, sharp, luma, frames_with_face,
  frames, motion}}}`) or a bare camera map, validates it and prints the
  normalized map. The sidecar's `--faces` row list is a different shape and
  is refused rather than scored as empty. This is the per-camera input for
  the visual angle judge.

- `clipgen plan --angles --angle-fixture FILE [--judge-cams C1,C2,...]
  [--per-cam FILE] [--work-cams C1,C2] [--frames FILE] [--face-cam N]
  [--crop-target material|motion] [--overhead-split] [--material-view]` uses a recorded
  visual-angle judge reply (`best_cam`/`spans`; `segments` is parsed but a
  segments-only reply is refused because the fixture planner does not map live
  segment indexes yet) instead of the deterministic planner: source-time spans
  are clipped to the candidate and the camera asset, gap-filled with the
  previous camera, frame-snapped and merged; unknown cameras are dropped, and
  an empty or non-covering reply falls back to `plan_angles`. With a non-empty
  `--per-cam`, holds over 12s (fixed, independent of `--angle-hold`) are split
  into ~8s pieces at transcript pauses, alternating to usable scored cameras
  (`--work-cams` requires `--per-cam`, defaults 2,3; non-work cameras first
  when leaving a work shot); cameras without a score are not used once scores
  are supplied. With `--frames` (rows of `cam`, `t`, `faces[].yaw`,
  `vivid`/`subject`/`material`, `sharp`, `luma3`; `luma3` must be three
  finite numbers), a pumping crop window (luma sigma over 12) re-angles to the
  steadiest covering camera, unusable work spans re-angle to a work camera
  that shows material, off-camera face holds re-angle to a work camera, and a
  work cutaway opening on an empty frame shifts to the first visible work
  frame (`--face-cam` defaults 1). A work span with no sampled rows is left
  as planned: a gap is missing data, not an empty shot.

- `nile sheet --asset ID --start T --end T [--cams 1,2] [--columns N]
  [--width PX] [--height PX] [--cam CAM=FILE] --out IMAGE` builds the contact
  sheet on the nile side (one row per camera, at most 12; one column per
  sample), either from the project's `CAM n` groups or explicit `--cam` rows. The clip expert
  never spawns ffmpeg; this is the image `--judge-sheet` consumes.

- `clipgen plan --camera-decisions FILE` applies a decision file after the judge
and **before** crop planning, so the crop keys regenerate for the pinned
camera: `{"windows":[{"from":S,"to":T,"cam":N}]}`. A span is changed only when
more than half of it overlaps a window. This is the Jev hook: a System One
decision (`jev-1.14`) can pick the camera for a low-motion face span, and the
window file carries that choice into the planner. On clip_02, a Jev decision
that pins CAM 2 over the 753.5–762.5 s confirmation window gave five-sample
67% camera / 9.2 pt crop / 11-of-13 human beats, against 46% / 13.8 / 6-of-13
without it. The live Jev route needs a valid OpenCode Go `OPENCODE_API_KEY`;
the decision file itself is plain JSON. Automatic Jev camera choice is
**experimental and not safe to default**: on all 16 approved spans the
text-only decision collapsed to CAM 2 (7/16, exactly the CAM 2 base rate;
0.2 s batched, 0.5 s isolated) and it also chose CAM 2 for the clip_01
reaction that the approved edit keeps on CAM 1. On six real cut pairs it
preferred the reference boundary 2/6. Review a generated window before
trusting it; the measured clip_02 gain came from a work-confirmation window
where CAM 2 is correct, not from general camera discrimination. `scripts/jev-camera.py --plan PLAN
--frames CV --transcript JSONL --out FILE` generates that file: it finds short
CAM 1 spans with low face motion, asks Jev for a camera, and keeps a window
only when the work probability is at least 0.8 and the face probability at
most 0.2 (`--answers` replays a fixture instead of a live call).

- `clipgen plan --angles --judge-sheet IMAGE [--judge-sheet IMAGE ...]
  [--judge-cams C1,C2,...] [--per-cam FILE] [--frames FILE]
  [--work-cams C1,C2] [--face-cam N] [--judge-model M] [--judge-bin PATH]
  [--crop-target material|motion] [--overhead-split] [--material-view]
  [--judge-agent A] [--judge-timeout SECS] [--directives FILE]` sends that
  prepared contact sheet to `opencode run` and plans the reply exactly like a
  fixture. Repeat `--judge-sheet` once per composite moment (order matters);
  a count mismatch is refused, and a single-span pick takes one sheet. Without
  sheets a composite follows the imported program cuts. With `--per-cam`, the
  sheet needs one row per scored usable camera;
  without it, one row per `CAM n` group. Columns must be evenly spaced from the
  candidate start. `--judge-cams` narrows the judged rows to those cameras:
  the prompt names only them and a reply naming any other camera is dropped,
  which is how an ATEM holding-slide source (for example `CAM 8` used for a
  "starting soon" card) stays out of the cut. The sheet must be built with the
  same `--cams` set. The expert checks neither and does not build the sheet
  (ffmpeg stays out of experts). `opencode` is the only model transport (nile
  keeps no HTTP stack); the default and supported judge model is
  `opencode-go/deepseek-v4.1-flash` (OpenCode Go), and `--judge-bin` replays a
  fake model in tests. `--judge-model` exists for one-off comparisons only; the
  measured medians for those runs are recorded in
  `~/.opencode/plan/nile-standalone-clip.md` and none of them beats the default
  under the no-crop-regression rule. Active `directives.json` rules are
  appended to the prompt.
  `--judge-sheet` and `--angle-fixture` are exclusive; `--per-cam` requires
  one of them, and `--frames` also works with `--turns` for speaker-aware
  crop. Live-judge span times are **clip-relative** (`0..duration`, matching
  the sheet columns and the transcript offsets) and are shifted by the
  candidate start before planning; `--angle-fixture` spans stay source-time.
  Only `best_cam` and `spans` are mapped:
  `segments`-only replies are refused, and a reply with no camera falls back
  to `plan_angles`; if there is no camera to judge (no `CAM n` group, or no
  scored usable camera) it falls back without a model call.

**Multi-sample selection does not recover a single approved mine.** Three
complete Carnation mines (same prompt, constraints and DeepSeek model, no
failed chunks) agree on clips 01/02 (support 3/3) but every later clip appears
in only one run (nine singleton clusters). Majority consensus keeps just the
two stable clips: 0.30 boundary IoU and 2/10 moments against the approved
selection, versus 0.30/0.30/0.40 and 2/2/4 moments for the three individual
samples. The approved clips 03–05 are one sample, not a modal target; filtering
by support removes the long-tail moments that occasionally match them. On
Berry, a complete same-miner mine still has 0/3 boundary overlap with the
local-miner reference, and its two nile samples agree on only one clip
(IoU 0.84, others 0.00). Selection is stable only for the strongest clip(s);
the residual is sampling variance, not boundary placement (0.72–1.00 wherever
the same moment is chosen).

A coverage-mode miner prompt (each candidate must be a distinct technique)
was measured over three Carnation mines and removed: union technique breadth
was unchanged (24/26 approved terms; individual 23/20/23 vs 21/22/24), but
approved-moment recall fell (aggregate 1/10, sample-union 3/10) versus the
baseline (2/10 and 4/10). Asking for breadth does not recover the approved
later moments; it trades them for other techniques.

Jev was also tried as a selection reviewer on the 11-candidate deduped pool:
score each clip for standalone quality, label its technique, and take a
coverage-aware top five. It picks a coherent distinct set (prep, shaping,
assembly, stem, troubleshooting) and 25 technique terms, but approved-moment
recall stays 2/10 (sample-union ceiling 4/10) and approved-term coverage is
21/26 — inside the individual-mine range. Jev ranks quality and diversity
well, but it does not recover the approved later moments, confirming those are
one editorial sample rather than a stable target.

**Selection is stochastic too.** Two complete DeepSeek mines of the Carnation
transcript (same prompt, constraints and model) agree exactly on the two
strongest clips (boundary IoU 1.00) but only 1/7 moments on the rest; mean
boundary IoU between the two samples is 0.43. On Berry, three complete mines
agree on one to two of three clips (leave-one-out single IoU 0.33–0.62);
the coverage/union aggregate is no better on Carnation (matches the best
single sample) and worse on Berry (1/3 moments vs 2/3 for a single mine).
`scripts/select-bench.py --limit N --reference SELECTION --samples A B C`
reproduces these boundary-IoU and moment-recall comparisons, including the
sample-union recall ceiling. `scripts/selection-coverage.py --reference REF
--samples A B C` measures a different axis: the distinct craft techniques in
the selected quotes. The approved Carnation set covers 26 terms; individual
mines cover 21/22/24 and their union 24/26 (only the words "cut" and "stem
wrap" are missing), while on Berry nile's union covers 13 terms against the
approved 1. Selection breadth is therefore at or above the approved set; the
remaining gap is which example/moment is chosen, not missing techniques. The
term list is a coarse proxy and measures breadth, not quality. That ceiling is **4/10** approved Carnation spans
(clip_03 and clip_05 never retrieved; clip_04 only 0.49) and **0/3** on Berry.
The approved later moments lie outside the miner's sampled distribution, so no
aggregator can recover them; further selection claims need a human-defined
coverage target, not more mines. Against the approved selection
the mean is 0.30, with 0.72–0.79 where the same moment is chosen and 0/8
reference moments retrieved for clips 03–05 (the miner proposed other complete
highlights instead). A single mine is one editorial sample, so selection parity
needs multiple mines before it can be called a retrieval gap. `clipgen select`
now prints each failed chunk's cause instead of only an index.

A work-object guard (a short, static face span that names the cup/petal/wire
moves to the work view) raised human-flagged beats to 7–11/13 but failed the
no-regression rule: crop median rose from 9.9 to 16.0 pt and plans collapsed to
one to three spans, so the guard and its flag were removed. The beats gain
came partly from collapsing the edit onto the reference's dominant camera, not
from better cuts.

The criterion also holds cross-show: on Berry clip_02 (approved, no human
feedback) a Claude edit matches the approved meta 24% camera with an identical
7/7 camera sequence and 6.8 pt crop, while nile matches that edit 71% camera,
5/7 midpoints and 0.1 pt crop. Time-weighted camera match moves with cut
instants; the camera sequence and midpoint metrics separate editorial choice
from timing. `clip-parity.py --compare-plan PLAN` re-scores an existing plan,
and `camera sequence LCS` reports order agreement without timing.

A span-level `work`/`talk` intent label in the judge prompt was measured and
removed: moving work-intent speaker spans to the work view left camera flat
(65%/44%) and dropped the held-out clip_02 human-beat median from 6/13 to
5/13, so it is not part of the default prompt.

**Where Jev fits.** Jev is a System One decision model: atomic, text-grounded
judgments with calibrated probabilities; code holds the decision logic. It is
not a planner and cannot judge what a camera shows from words alone. Suitable
pipeline judgments are therefore the text ones: routing feedback notes to
angle/crop/word actions, sentence-completeness and on-topic-end predicates for
candidate clips, preview/tease detection, technique labels, near-duplicate
questions, and "does moment B resolve the setup in moment A?" for composites.
Not suitable: which camera shows the action (needs the image), which cut is
better (editorial), or generating spans. Measured: routing 59 human feedback
notes to angle/crop/other is 50/59 (85%) in 0.21 s. The atomic selection
checks are stronger when each item is inline in its own question:
near-duplicate pair **6/6**, on-topic ending **7/8**, clean opening **8/8** in
0.19 s. Putting the same items in one shared state and asking per-item
questions without naming the item collapsed every task to the majority class;
the item belongs in the question. These four judgments are the Jev tasks worth
wiring into the selection post-filter and feedback triage.
`scripts/jev-filter-selection.py --selection raw.json --out filtered.json`
drops dangling openings, flags trailing endings and removes near-duplicate
candidates; `scripts/jev-route-feedback.py --show SHOW --out routed.json`
routes each feedback note to camera/crop/words with per-route probabilities.
Both call the Go decision endpoint with `OPENCODE_API_KEY` and accept
`--answers FILE` to replay a fixture. This is a genuine Jev task —
unlike the camera and cut-preference questions, which collapsed to the CAM 2
base rate and 2/6 reference agreement.

**Acceptance is inter-editor agreement, not equality to one approved cut.**
A one-off Claude edit of each Carnation clip, produced through the same planner
and compared with `--reference-plan`, agrees with the approved meta at 46%
(clip_01) and 36% (clip_02) camera; nile agrees with that independent edit at
61% and 71%, and with the approved meta at 66% and 46%. On the human-flagged
beats nile scores 8/11 and 6/13 against the approved edit, while the
independent edit scores 2/11 and 4/13. A single reference is therefore one
editorial choice, not ground truth; the 66%/46% figures are recorded as the
measured single-reference ceiling, and parity with one cut is not claimed.

Show names in the measurements below are case studies used to validate the
tool; no script or expert default points at them. Project paths are supplied
per run (`CLIP_MEDIA`, `COURSE_MEDIA`, `CLIP_QA_DIR`, ...).

The long-overhead split (`--overhead-split`), the material-view camera pass
(`--material-view`) and the motion crop target (`--crop-target motion`) are
opt-in. A work-narration keyword guard (re-angle face spans whose words still
describe the work) was measured and removed: on held-out clip_02 the
human-flagged-beat median stayed 6/13 with and without it, and crop regressed
from 9.9 to 13.8 pt. The missed beats are work-object confirmations
("the cup is going down, it's cupped upward") with no work keyword, and the
approved edit itself holds the face camera through a similar exchange, so the
rule needs editorial context rather than a lexicon. They were measured on the approved Carnation clip_01 and the held-out
clip_02 and none beat the defaults on both clips; the medians are recorded in
`~/.opencode/plan/nile-standalone-clip.md`. The candidate/scope is pinned by
`scripts/clip-parity.py`, which reports camera-time match, the camera at each
reference midpoint (per-beat camera choice) and cut-boundary precision/recall
(edit rhythm) so the two gaps stay separable. `scripts/feedback-beats.py
--show SHOW --clip ID --plan PLAN [--reference-plan PLAN]` aligns the
project's human feedback notes
to the transcript and reports how many flagged beats the plan's camera matches
in the chosen reference edit (the approved meta by default, or another plan
with `--reference-plan`), which separates beat-level agreement from
time-weighted parity. `clip-parity.py --reference-plan PLAN` compares a plan
against another plan instead of the frozen meta, which is how an independent
editor's cut is used as a second reference. `nile sheet` now
builds the live judge's contact sheet, and the correction loop distils feedback
directives and applies camera pins, window trims, cut-off extensions, crop
nudges and measured crop anchors.

## Clip feedback cases

`clipgen feedback` turns note/marker annotations on the active sequence (or
`--sequence`) into cases under the expert workspace's `cases/`. The editor's
`:watch` panel writes those notes: it lists every sequence, plays one in the
monitor, and `a` pauses at the playhead to add a timeline note, so the same
annotation is what `feedback` reads. It infers a
category (`sync`, `audio`, `exposure`, `angle`, `crop`, `timing`, `other`),
records the annotation id, time, text and resolved state, and matches the same
sequence/category within 250 ms to the existing case, so re-flagging one moment
reopens it instead of creating twins. A resolved annotation moves an
annotation-owned case to `addressed` only when every note at that moment is
resolved; a human `dismissed` case is never overwritten. A note deleted from
the project retires its case as `dismissed` with `data.retired`. Source anchors
are keyed by their own asset/group clock, timeline anchors by the track-local
timeline time; a dangling anchor is skipped. Expectation annotations are
checks, not feedback, and are skipped. `--dismiss CASE` moves a case to
`dismissed` (kept in the registry, excluded from directives/corrections and
never reopened by a sync); `--reopen CASE` returns it to `open` and clears a
`retired` mark (a case whose note is gone is retired again by the next sync).
The two lists are one batch: every id is checked, and a missing id or the same
id in both lists changes nothing.
`clipgen directives [--sequence ID] [--output PATH] [--write]` distils the
active angle cases into `directives.json` (`rules` with `status`, `rule`,
`kind` and `sources`). Speaker-hold notes win ties, then work/show notes; each rule names
its source case ids, and every case that did not feed a rule is listed as
`unresolved` by category rather than guessed. Without `--write` it is a dry
run; `--write` stores the file atomically in the expert workspace and merges
rules by kind (the two angle directions replace each other, latest write wins)
or text, unioning sources; writing another sequence does not drop the first's
rules, a retired rule stays retired, and `--replace` overwrites instead.
`--case ID` (repeatable) re-distils only those cases, and `--drop-case ID`
removes that case's provenance from the file's rules; a rule left with no
sources is dropped, while a hand-written rule with no provenance stays. An
unselected case's rules in the same write are kept.
`--directives` tries an explicit path as given, then the workspace copy, and
with no flag the workspace `directives.json` auto-loads for `select`/`plan`.
- `clipgen corrections [--sequence ID] [--output PATH] [--face-cam N]
  [--write] [--replace]` turns notes into hard source-time pins and window
  trims
  (`corrections.json`: `sequence`, `pins`, `avoid`, `windows`, `cutoffs`,
  `crops`, `crop_anchors`, `unresolved`; avoid/cutoff/crop entries carry
  `sequence` and `sources`). `--case ID` re-distils only those cases' entries
  and keeps the other cases' entries in that sequence; `--drop-case ID`
  removes that case's provenance from every entry; an entry left with no
  sources is dropped, while a hand-written one stays. A drop id with no
  matching provenance is a no-op. A note naming one
  camera pins it from the note to the end of that clip; a "stay on the
  speaker/host" note pins the face camera; "avoid cam N" excludes it (the
  leftmost avoid phrase wins). A timing/other note ("start with…", "trim the
  end", "end early") moves the candidate start/end to that source time before
  planning, never below one frame; a note whose clock asset is not the
  candidate does not apply. A cut-off/clipped note extends the end to the
  containing transcript word's end (a no-op when the picker's padding already
  ends past that word). A crop note with "crop here", "anchor", "on the
  subject" or "follow the subject" records a measured anchor at that source
  time; with a `--crop-analysis` subject-box product the follow curve's
  nearest measured x (within 2 s) is pinned there, without one the anchor is a
  no-op. Scale/shift nudges apply independently. Notes naming several cameras ("cam 2 or 3"), mixing both
  timing directions, negating a cue, or resolving to no correction are listed
  as `unresolved`. `--corrections` resolves like `--directives` (caller path,
  then workspace, auto-load with no flag); `plan` trims the candidate first,
  then overlays the pins on the judge and deterministic paths when angles run,
  a pin wins over avoid, and avoid re-angles to the lowest non-excluded
  covering camera. Pins need `CAM n` project groups;
  entries are tagged with their sequence, so a write regenerates only that
  sequence's pins/avoid/window/cutoff/crop/crop anchors (`--replace` drops
  every sequence's entries).

The loop is then `clipgen select` or `plan --directives directives.json`
(`--corrections` too; the live judge treats the rules as authoritative),
human approval, and `clipgen deliver`, which re-renders.
This is the deterministic annotation path, not clipgen's mpv flag watcher.

- `clipgen status` prints a read-only workspace summary: intents with state
  counts, deliverables/reports, directives/corrections presence, case counts
  and selection files. Batch assembly is not offered: an approved intent
  applies against its own base revision, so delivering one makes the remaining
  approved intents stale; re-propose and re-approve each next clip.

- `clipgen audit --plan FILE [--words FILE] [--subjects FILE] [--face-cam N]
  [--rendered FILE [--source FILE --source-start T] [--probe-fps R]
  [--project FILE] [--nile BIN]]`
  audits one plan: entry/exit lead/tail, words clipped at the window edges and
  sentence-onset checks (needs `--words`), crop windows spanning an angle cut
  or a sliver, scaled windows, and CAM1 windows that miss every seat from
  `--subjects`. Camera checks need `CAM n` in the asset names; each pasted
  angle's static or keyed window is audited inside its own span. It prints
  `findings`, `entry_exit`, `crop_windows` and `checked`. With `--rendered`,
  `nile frames --file` samples the export and the audit adds a `media` object:
  duplicate-frame runs, pumping measured **inside each shot** (cut points come
  from the plan's video pastes), and, when `--source`/`--source-start` are
  given, the mean absolute luma difference against the source window.
- `clipgen deliverables [--out PATH] [--prune]` reads `reports/intent-*.json`
  and lists each recorded output (exists/bytes). `--out` collects the existing
  renders as `intent-N.mp4` in a workspace-relative folder (hard link, else
  copy), refusing a report outside the workspace; `--prune` removes stale
  `.mp4` files in that folder only.

- `clipgen cv --project DIR --asset NAME --start T [--duration D] [--fps R]
  --out PATH [--sheet PATH] [--cam N] [--width N] [--height N]
  [--face-model FILE] [--landmark-model FILE] [--python BIN]
  [--cv-script FILE] [--nile BIN] [--frames-dir PATH | --keep-frames]
  [--allow-no-faces]` samples one pooled video window through `nile frames`,
  runs `python/ml/visual_cv.py --frames-dir` (YuNet, else Haar; an explicit
  `--face-model` must load), and writes the per-frame rows `plan --frames`,
  `subjects` and `speakers` read. Each row also carries `motion`
  (`x`/`y`/`frac`), the centroid of changed pixels across consecutive
  samples, plus `vivid`/`material` work-region centroids (warm/skin columns
  for the hands and pale material; saturated objects). `plan --crop-motion
  --frames FILE` uses the material centre first, then vivid, then the motion
  centroid to pan the
  9:16 window with the work (hands, tools) instead of a static centre crop;
  a manual crop nudge or `--crop-analysis` still wins. On a composite or an
  angle cut the keys are rebuilt per pasted span from that span's own camera
  rows, so a close-up pans while a wide host shot stays centred; a face
  camera is not panned by hand motion. Work cameras use their own per-span
  moving-hands lock; diarized speaker turns apply only to the face camera (a
  former whole-clip side lock let the close-up's clusters pull the overhead
  crop to the speaker's seat). Rows that carry only luma/activity
  (no `vivid`/`material`/`subject`, faces or `luma3`) do not drive the visual
  backstops: absent data is not an empty shot, and re-angling every work span
  to the face camera would collapse a judged multicam plan to one shot. `--out`/`--sheet` are workspace-relative;
  the sheet goes through `nile sheet`. The optional backend is
  `python/ml/requirements-cv.txt` plus the YuNet and 68-landmark ONNX models;
  pass `--face-model`/`--landmark-model` when they are not beside the script.
  A sidecar reporting `facesAvailable:false` is refused unless
  `--allow-no-faces`; scratch PPMs
  are deleted unless kept. Rows carry `cam`, `t`, `luma`, `activity` and
  `faces` (`x`/`w`/`yaw`/`mar` with the landmark model); the sidecar does not
  emit clipgen's `luma3`/`sharp`/`vivid`/`subject`, so those backstops leave
  the plan alone. One invocation stamps one camera; run it per camera or use
  `subjects` for the show map.
- `clipgen verify --frames FILE [--hands 2,3]` scores per-frame CV rows of a
  rendered clip (`cam`, `t`, `faces[].x/w/yaw`, `vivid`/`subject`): a face row
  passes when a face at least 8% wide is fully inside the 9:16 window (an
  off-camera gaze is flagged separately), a hands row passes on visible work
  and is unchecked when the detector sees neither. Failure times are
  rendered-clip seconds, rounded to 0.1 s. It prints `checked`, `passed`,
  `unchecked`, `failures` and `score`. Sampling the render,
  crop-target/stability checks and brightness/duplicate scans stay external.

- `clipgen subjects --frames FILE [--face-cam 1] [--hands 2,3]` derives the
  show-level map from the same CV rows: stable face seats for every sampled
  camera (one `single` seat or a `left`/`right` pair, from variance-split
  clustering that survives a bridged pair) and a `vivid` work timeline per
  hands camera
  (`part`, `t`, `x`, `y`). It prints `version`, `seats`, `work` and `samples`;
  sampling the ISO files stays external.

- `clipgen speakers --frames FILE --turns FILE [--speaker-pin SPK=SIDE]` maps
  each diarized speaker to `left`/`right`/`off`/`unknown` from mouth activity:
  during a speaker's turns their side's MAR rises above its resting level while
  the listener's stays near rest, and only turns covered by sampled frames
  count. A fully pinned map is trusted outright; a partial pin overlays the
  auto result without inflating its confidence. Turns take a JSON array or
  JSONL (`start`, `end`, `speaker`).

## Clip preflight

`clip` derives a 9:16 sequence from a source sequence, so that source needs a
frame rate at export: a base clip added with `nile add` (or an import), a pool
paste of a video clip (the engine adopts the inserted clip's asset rate), or an
explicit `nile sequence add NAME --fps RATE` (then `nile sequence use ID`)
fills it. An audio-only insert still leaves it unset. Without a rate the intent
applies but its export fails inside the engine with "no frame rate set — add a
clip first".

`clip_expert::preflight` checks the **active** sequence in `plan`/`propose`
(they derive from it). `deliver` checks the approved intent's own `sequence`
with `preflight_sequence`: that is the derive source and may not be the active
sequence, so a session pointed at a rate-having sequence must not mask a
rate-less source. Both refuse with `Error::NoBaseRate` ("the sequence has no
frame rate; paste a video clip or set its fps explicitly") before the intent is
proposed or applied.

`clipgen seed` filters transcript words whose `end <= start` or that fall
outside the asset (reporting the count), so a real ASR transcript's few invalid
tokens do not sink an otherwise usable transcript. It accepts the expert
fixture shape or a clipgen `transcript.jsonl` (`--jsonl` + `--asset`).

## Clip audio

`clipgen plan`/`propose` compile **both** aspects from one candidate: the
9:16 crop is the primary intent work and the source-aspect deliverable is the
intent's alternate. One approval/CAS transaction creates both sequences;
`clipgen deliver` renders both files and reports. Each aspect pastes the
candidate, deletes the old base span, clears every non-base track, and then
composes the sound; only the portrait plan adds crop effects. A clip is the base picture window plus its
mic, not the show's overlays or the whole programme audio, so the derived
duration is the candidate's. When the source sequence has a separate audio
track, only the candidate's show-clock window is pasted at timeline zero
(every overlapping mic part, trimmed at the window edges, not one paste per
camera angle). A base clip at non-1x speed retimes the mic by the same factor
so the sound stays as long as the pasted picture. The mapping normally needs
one base video clip to contain the candidate source window. A window across a
show cut falls back to the camera part's show offset and the mic session clock
when the mic track starts at zero on its own clock (the ATEM import case); a
later ATEM part starts at 0 in its own file, so its
`group_start - file_start` offset is added; a candidate in an off-air gap uses
the asset's one shared offset; a group-less program uses its base clips'
unique `clip_start - asset_in` origin; a
mic offset or non-1x rate,
a mic gap, a missing mic clip, or more than one audio track holding material
is `AudioMapping`/`AudioCoverage`/`AudioAmbiguous`, never silent, guessed or
full-show audio. The applied clips are read back from a derived simulation,
so off-grid rounding in the payload matches the exported sequence. When a
mic is composed, the derived sequence's audio source is set to `tracks` so
camera scratch audio is not mixed in; a show without a separate audio track
inherits `mix` and keeps the embedded-audio path. The
plan payload (`clip.plan/8`) and delivery report (`clip.report/5`) record the
aspect, track, assets, source/timeline ranges and audio rate. Deliverables
default to `deliverables/intent-<id>-9x16.mp4` and `-16x9.mp4`; the portrait
report keeps `reports/intent-<id>.json`, the landscape one is
`reports/intent-<id>-16x9.json`. The intent review panel reports both the
primary and alternate counts, and `nile intent show` prints both action lists
and payloads; approve the brief for both. Undo after a dual apply reverses
the active (primary) aspect only, so reverse the alternate separately.

## Transcripts and diarization

`nile transcribe --asset <pooled video> --audio <file> [--model REPO]
[--glossary TEXT] [--language CODE] [--diarize] [--diarization-out FILE]
[--force]` runs the Python ML sidecars. It extracts a 16 kHz mono proxy,
runs `python/ml/transcribe.py` (chunked mlx-whisper with word timestamps,
quiet-cut chunking and the glossary prompt), validates words against the
**video asset's** clock/duration, stores the transcript as `t1-…` and prints
the hash. Invalid ASR tokens are dropped with a count; an all-invalid decode
is refused. `--diarize` runs `python/ml/diarize.py` on the same audio and
writes `{start,end,speaker}` JSONL to `analysis/turns-<hash>.jsonl` (or
`--diarization-out`), printing the path. Sidecar work is cached under
`cache/transcribe` and re-run when the audio, script, model or options
change; `--force` bypasses it. Run it once before an expert session:

```sh
nile --project nile.json transcribe --asset CAM1.mp4 --audio MIC1.wav --diarize
```

The clip expert reads the stored transcript directly and takes the turns file
as `--turns`. `seed --jsonl` remains for imported/legacy transcripts. Known
limits: turns are shape-validated but not duration-bounded; `--ranges` is a
direct-script option; there is no serve/job variant yet. Full install and
sidecar details are in `docs/transcribe.md`.

## Course expert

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
