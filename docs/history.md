# nile — landed history

Milestone-by-milestone record, moved out of `PLAN.md` on 2026-12-09. The forward roadmap is `PLAN.md`; this file keeps the measurements and the acceptance notes that should not be lost.

## Releases
Release tags start at `v0.2.0` (2026-12-14), cut from the audit-remediation and close-out merge with project v27/history v30/protocol v6. Tags live on `main` and are immutable. SemVer `0.x`: minor for schema/protocol/CLI breaks, patch for fixes; `nile --version` prints product plus independent schema versions. Release v0.3.0 (2026-12-21) ships project v32/history v35/protocol v6, render 15 and evidence 2. The post-v0.3.0 tree is workspace 0.4.0 (project v38/history v41, protocol v6, render 17, evidence 2) pending its release tag.

## Full-fade clip identity (2026-12-20)
`T-20261213-full-fade-clip-identity` keeps a consumed clip's id on the full-fade `TransitionSource::Clip` side as `owner` (project v32 / history v35), retiring the id while the span lives so effects, annotations and `dd` keep the same addressing; `nile project migrate` converts v25/v26/v28/v29/v30/v31→v32 (old full-fade spans gain fresh owner ids) and resets pre-v35 history.

## Eq color controls (2026-12-19)
`T-20261218-color-controls` adds keyframeable `eq` temperature/tint/highlights/shadows (project v31 / history v34).

## Text titles and the keyed-effect stack (2026-12-15)
`T-20261210-text-tool` added `Segment::Text` (project v28 / history v31) and `T-20261215-keyed-effect-stack` generalized keyframes and crop into one canvas-space stack compiler (project v29 / history v32); `nile project migrate` converts v25/v26/v28/v29/v30/v31→v32 and resets pre-v35 history.

## Colored dip transitions (2026-12-17)

`T-20261217-dip-to-color-transitions` adds `TransitionKind::Dip { color: Rgb }` through white/black/#rrggbb as two frame-exact fade halves (project v30 / history v33).

### Clip-expert canvas-space reframe (2026-12-15)

`T-20261215-clip-expert-reframe` adapted the clip planner and CV checks to canvas-space crop. Each planned span keeps its authored `Crop` and compiles fit-aware `Offset`/`Scale` after it (`cover` centres a target-aspect viewport with source-pixel headroom; `stretch` is a full non-uniform canvas), omitting identity placement; keyed derived parameters are frame-lattice sampled and tolerance-simplified, a negative origin keeps the crop's static base placement, and landscape reframes over `contain`/over-cap stretch derive `cover`. `clipgen audit` reads the authored window; keyed `scale`/`offset` geometry and `cover` `subject-in-frame` are modeled
(blends stay unverifiable). Old keyed-crop plans need re-planning/re-rendering; pixel fixtures cover panned portrait and vertical landscape renders.

## Agentic protocol hardening (2026-12-14)

`T-20261213-agentic-protocol-hardening` landed in three stages. `--stdio`
took `serve.lock` (with `--no-lock` for pipes/tests), session stamps refuse a
stale CLI save while the server adopts a foreign CLI edit, and `action.apply`
reports `diff`, clamp `warnings`, timeline-ordered `created` ids and the exact
`anchor`. Every `-32602` carries `data.kind`; an explicit paste clip must send
the `0` sentinel (protocol v6). `hello` exposes the connection `client`, the
`register_owner`/`anchor_owner` and `read_only`, and a register paste from
another client is a `register_owned` refusal. The final gate reported 3640
passed (2940 default + 700 headless), plus release/install/demo.

## Timeline NLE alignment (2026-12-12)

Five read-only probes (trim/gaps, insert/delete/range, transitions/speed, multi-track/undo/playhead and the agentic protocol) emulated human and
automation users, including erratic sequences. The refinement fixed unsnapped positional targeting, the one-frame trim clamp (a trim never deletes a clip),
stable `--clip`/`--seg` trims, transition-sync and edge-fade/range-paste/standalone-transition integrity, far-edge insert and in-blend overwrite black
frames, zero-speed paste panics and the clamp-dropped phantom history entry. New semantics: a full-clip fade is a transition-only span, a retime consumes
handles and may shrink a blend to one frame, and range `--lift` leaves a same-length gap while Extract stays the default. The base-track master and
end-aligned transitions remain deliberate. The integration gate reported 3549 passed (2888 default + 664 headless), with the release build, install and demo.

## Track sync toggle (2026-12-13)

`T-20261213-track-sync-toggle` (merged `b7cf3d7d`) exposed the v27 flag through
the action catalog: `Action::TrackSync` (slot 30) parses `track sync N on|off`
for both `nile` and `:track`, is one undoable track-list change, and refuses the
master's `off`. Listings show `(sync off)`; AGENTS/README/docs name it.

## Track sync v27 (2026-12-13)

`T-20261210-track-sync-lock` (merged `ba9cba4a`) added project **v27**:
`Track.sync` (default true) lets a non-base track keep its own time when the
base video track changes length; the first video track is still the master
(`clamp_project` repairs it with a reported note, `validate` refuses a
persisted opt-out). `nile project migrate` accepts v25/v26 (v26 only gains the
default). Schema pair: **project v27 / history v30**.

## History v30 (2026-12-13)

`T-20261210-trackchange-start-frame` (merged `723eae16`) removed the unused
`TrackChange.start_frame` and bumped the undo sidecar to **v30**
(project v26 / history v30). A v29 sidecar is refused by the version gate;
`nile project migrate` backs it up and resets it, leaving the project intact.
The version pair is recorded here; the canonical constants stay in
`PROJECT_VERSION`/`HISTORY_VERSION`.

## Docs/CLI parity guard (2026-12-12)

`T-20261212-docs-cli-parity` (merged `ea174ff8`) added a hermetic
`docs_grammar` test: fenced `nile <verb>` tokens and the reverse visible-verb
set are checked against `Cli::command()`, the README's seven `:verb`
(`nile verb`) pairs resolve, and its TUI-only list matches `COMMAND_HELP` in
both directions. A mutated copy proves the failure names the bogus verb and
line; `edit` is skipped headless.

## Dual-apply undo (2026-12-12)

`T-20261210-dual-apply-undo` (merged `05b233a1`) needed no production change:
separate primary/alternate work already records one history entry per aspect,
and a single work batch stays one entry by design. The slice pins the exact
effect order through apply/undo/redo at the model and protocol layers, pins
the one-batch invariant, shows the per-stack behavior of a dual-aspect intent,
and documents the distinction.

## CV rows and crop analysis (2026-12-12)

`T-20261210-clipgen-cv-rows` (merged `901af5ac`) enriched the `clipgen cv`
sidecar rows: `luma3` (column-centre thirds), with `--crop-analysis HASH`
validating a `subject_boxes` product and adding `subject` rows at the sampled
source times (nearest/largest face, reported as `subject_rows`; no coverage is
a typed refusal). A checked-in `cv-rows` fixture and a `parity.clip_common`
row check (finite three-number `luma3`) pin the contract.

## Intent CAS naming (2026-12-12)

`T-20261210-intent-assemble-cas` (merged `d35ceed1`) unblocked the external
batch `assemble` loop: `RevisionConflict` carries an optional `intent`, and
`intent.apply` names the stale id when an intent's own build baseline moved
(the request-token conflict keeps its old shape). A `behaviour_intent` test
walks deliver → stale refusal by id → re-propose → re-approve → apply.

## Complexity ratchet (2026-12-12)

T6 landed as `T-20261212-complexity-ratchet` (merged `b321b225`): a dependency-free
`scripts/complexity-budget.sh` joins `line-budget.sh` in the gate and
ratchets what files cannot see — functions over 120 code lines, files over 40
`pub` items, and any new `#[allow(dead_code)]`. Its baseline
(`scripts/complexity-budget.txt`, 43 entries: 37 functions, 2 pub files, 4
allowances) may only shrink; `--update` refuses to add or raise, and
`--self-test` proves the refusals plus the scanner's string/comment,
`cfg(test)`, `pub async` and multi-lint edges. Warm run ~0.28 s.

## One CLI/`:cmd` grammar (2026-12-12)

T4 landed as `T-20261212-cli-cmd-schema` (merged `51d48612`, seven commits over
`5799035c`). `nle-core::action::parse_tokens` now accepts an already-split
argv, and the CLI routes every catalog verb through it after clap; the
440-line `to_action` and its target/edge/range helpers are gone. Clap keeps
the help/usage surface, so the T1 snapshots stay byte-identical. `remove` and
`speed` keep a ten-line typed adapter because their positionals differ from
the `:` spelling. Shared checks moved into the parser: check-flags without
`--expect`, the inert source-note `--track`, gap/transition numeric forms, and
the `--` sentinel. Tests drive argv through `catalog_action`; the footprint
test now also scans the parser for flags clap does not declare. Measured
production 57,367 → 56,964 (**−403**), raw −555; the full gate reported 3,454
passed. T5 was measured at 114 wrapper lines (a forwarding macro would save
under 100) and closed `dropped`, so T6 is the last slice.

## API surface (2026-12-12)

T3 landed as `T-20261212-api-surface` (merged `e44d3932`, nine commits over
`e42bff00`): test-only direct session methods and the TUI-only remote/job
helpers are feature-gated (or deleted), the four TUI cache modules compile
only with `tui` while `cache_prune.rs` stays headless and now owns the cache
directory names, and monitor-only preview/stream/still code is gated without
touching bare `nile edl`. The root facade lost 44 uncalled `pub use`s (34
`nle-core`, 10 `nle-ffmpeg`); 152/36 remain, all with a cross-crate code
caller except `TimeMapError`/`TimeSpan`, which `TimeMap`'s signature needs.
Production lines fell 57,395 → 57,367 (**−28**), test lines rose 68,469 →
68,519 as two headless `cache_prune` tests replaced four TUI cache modules'
tests (headless unit 344 → 330). `allow(dead_code)` is four attributes, with
no `cfg_attr(not(feature = "tui"), …)` left; both clippy gates, rustdoc and
the parity snapshots are green, and the full gate reported 3,444 passed
(2,797 default / 647 headless). T3 was below the parent's −150…−400 line
target by design: it removed dead surface, not algorithms.

## Fixture centralization (2026-12-12)

T2 landed as `T-20261212-test-support` (merged `42925552`): a feature-gated
`nle-core::testing` module (`Probe`, `TestProject`, shared `clip`/`gap`/
`probe_report`), dev-only `testing` features in `nle-ffmpeg`/`nle-cli`, and
the probe-helper migration in core/ffmpeg/cli. Measured −370 lines against
`b194b192`; the original −2,000 estimate was re-scoped after the duplicate
windows turned out to be mostly assertion bodies. Its expert/scaffold follow-up
(`T-20261212-scaffold-fixtures`, merged `6ab0bbda`) added the `testing`
dev-dependency to both experts, replaced ~19 expert probes, and moved 14
ffmpeg graph scaffolds to `TestProject`; −307 lines, for a combined −677 from
`b194b192`. Both gates: 3,456 passed / 0 failed, headless 661, demo included.

## Parity harness (2026-12-12)

T1 of `T-20261212-code-reduction-parity` landed as
`T-20261212-code-parity-harness` (merged `ba928aaa`). It snapshots the real
`nile <path> --help` output for every visible command in the default and
headless builds, the TUI `:help`/usage text, the 42-method wire catalog with a
reply-kind set, and all 30 action JSON rows under `scripts/parity/`;
`scripts/parity.sh` captures/checks them and `scripts/measure-code.sh` records
the baseline. A review pass found and fixed eight gaps (long-form help,
headless coverage, capture-marker leakage, `tests.rs` classification,
reply/action coverage, and the scanner's function-table bug). Baseline on
`main`: 56,656 production / 68,403 test lines in `crates/`; full gate 3,431
passed / 0 failed (headless 654), release build and demo included.

## Parallel ticket batch (2026-12-12)

Four claimed tickets landed together. Derived sequences can pin an export tier
in `origin.derived.spec.preset` and clear it with `--inherit`; regeneration can
re-pin a legacy copy once. Crop stability moved in-tree as the authored-plan
`crop-stable` check, while duplicate, pumping and rendered-vs-source probes
stay with `clipgen audit`. `transcribe` gained `--audio-group` and catalog-time
`--ranges` plus an additive synchronous `transcribe` serve request (no durable
job record). The clip expert now reframes any target-aspect mismatch with a
keyed, half-pixel-safe centred crop; the audit's percent-height check and seat
limit were corrected at the same time. Integration full gate on `main`: 3446
passed / 0 failed / 0 ignored (default 2787 + headless 659), release build and
demo included.

## Bounded preview warmup (2026-12-09)

The monitor no longer warms an entire active sequence. It renders a 6 s behind / 30 s ahead scope around the playhead,
cuts the six-second chunk containing the playhead into 1 s chunks for a fast first picture, and starts a new focused build
when playback reaches the warmed edge; the old EDL keeps playing until the new playhead window is ready. Scoped builds
skip the whole-timeline audio master, which on an 84-minute 8-camera show dominated startup; the full build still computes
it. Every preview proxy now caps its long edge at 1280 px (720p for a 16:9 show), including sequences under 30 s, so a 28 s 1080p camera clip no longer renders at full canvas.

## Marker mode and sequence markers (2026-12-09)

The watch panel is gone; `m`/`:markers` opens a marker panel that follows the
playhead, so every Normal navigation key keeps working. `↑`/`↓` select a
marker, Enter jumps to it, `e` edits its title, `a` composes a new title,
`x` removes it and `c` resolves it. Point markers are sequence-level
(`Anchor::Sequence`): they sit on gaps and survive deleting their clip; range
markers stay clip-relative. `project v26 / history v29` carries the new anchor
and `AnnotationRetitle` in the action catalog. The composer wraps long titles
at the panel width; the timeline title carries the marker count.

## Refactor slices (2026-12-09)

Six bounded refactors landed with behavior, wire and state formats unchanged:
the clip/course experts grouped by stage; Jev fixture tests plus a
`scripts/parity/` split; `nle-protocol` call/transport and `nle-core`
intent/history split; TUI extend/timeline split; a keyed-crop fit × aspect ×
speed contract matrix; and the expert/roadmap docs split (this file). Each
slice passed the full gate on its branch and again on `main`
(3172–3176 tests depending on the added matrix), with CI green after the
final code push. The one red run (`refactor/jev-tests`) failed downloading
ffmpeg with an HTTP 500; later pushes covered the same code.

Project and command: **nile**. Status: **M5 shipped; post-M5 polish shipped;
M6 shipped** (presets, bench and the opt-in chunk scheduler/cache; auto stays
single-worker until a workload shows a win); **pre-merge engine readiness
complete; structural pass complete** (module trees, docs lint, line budget,
per-slice gate, fixture cache, monitor PSNR). **Chapter markers (project v26 /
history v29), sequence fit (project v22), keyed-crop fit (report v2), the history log,
derived-sequence regeneration, a TUI sequence switcher, capped hardware-first
proxies, windowed playhead-first previews, ATEM switcher-log import, protocol
analysis methods, external analysis products, `nile frames` evidence and
optional crop-keyframe easing shipped.** **Expert foundation: manifests/capability
checks, intents/approval, the expert-kit client, a clip vertical and a
read-only course review are merged.** Follow-ups merged too: ATEM graphics
tails, long-mic chunking, invalid-ASR filtering, clip preflight and
fps-on-paste; clip mining/selection with the `opencode run` miner, chunk cache,
JSONL transcript ingest, selection-driven `plan`/`propose`/`deliver`, the
reviewer pass, subject-aware keyed crop planning, deterministic
program-timeline angle cuts and annotation-driven feedback cases are in. The
course expert now has the outline/step catalogs, transcript excerpts, verdict
sanitation, transcript/delivery classification with step override, the chunked
outline-mapping prompt, map-answer hygiene/merge, per-item classification with
grounded step verdicts, the live outline-mapping runner with prompt cache,
visual scoring/sampling plans and scoring CLI, the automatic step pass, pickup
synthesis, the pickup-day sheet, the inventory-aware materials report and safe
note publishing, the Python visual sidecar, frame scoring and the end-to-end
nile-frames verifier, window-signature reuse and pure audio verification are
in; the optional real-material parity harness (`scripts/course-parity.py`)
pins outline/steps/pickups/audio and replays the reference coverage
classification; audio clipping is folded into the coverage block and the
materials mic column/summary; the visual sidecar uses YuNet/Haar faces and
reports when no detector is installed, verified on the Berry example shoot by
`scripts/course-real-media.py` (project setup, one sampled window, live/face
assertions); the Carnation candidate/scope is pinned by
`scripts/clip-parity.py`, the clip per-camera CV input is read
(`clipgen visual-score --per-cam`), and a judge reply fixture plus the
variety and per-frame brightness/work/gaze/cut-in backstops now plan
clipped/filled spans (`clipgen plan --angles --angle-fixture --per-cam
--frames`). A live judge consumes a prepared contact sheet through
`opencode run` (`clipgen plan --angles --judge-sheet`), with the sheet built by
`nile sheet`; feedback cases distil into `directives.json` and hard camera
pins/window trims, cut-off extension and crop nudges
(`clipgen directives`/`corrections`), including measured crop anchors from a
subject-box product. **Clipgen port (2026-12-06): the non-interactive surface is complete.**
Clip: mining/selection, fixture/live judge, backstops, sheets, `cv` frame
sampling, speaker-aware crop (`subjects`/`speakers`), directives/corrections
with dismiss/drop, `verify`, `status`, `deliverables`, plan-level `audit`, and
the TUI marker review mode. Course:
inventory/plan/outline, map/steps (both `--concurrency`), classify,
verify/CV/audio, materials/pickup-list and the combined `report`.
`nile transcribe` ports the ASR/diarization sidecars (`python/ml/transcribe.py`,
`diarize.py`): a 16 kHz mono proxy, word timings on the video asset's clock,
`t1-…` transcript storage, turns JSONL, and sidecar caching. The clip expert
reads that transcript and the turns directly.
The optional QA harnesses replay checked-in fixtures instead of executing the
reference JS. Plans clear every non-base track and compose the candidate's
show-clock mic window at zero, recorded in the plan payload and delivery
report; a mic plan also sets the derived sequence to `audio_source=tracks`,
so camera scratch audio stays out. A show without a separate audio track
inherits `mix` and keeps the embedded-audio path. One dual-aspect intent now
carries the 9:16 primary and the source-aspect alternate; one approval
applies both and `deliver` renders both files (there is no primary-only
apply, since the intent is marked applied once). **Real Berry acceptance
(2026-12-06):** CAM 1/MIC 1, `t1-7574e0755e83f0fd`, 52.458 s clip, 9:16 and
16:9 renders with AAC mic audio, both checks pass, and YuNet/68-landmark CV
rows cover 104/104 sampled frames (the centred presenter leaves the speaker
side unknown, so the crop stays centred); no `~/clip-generator` runtime use.
**Real Carnation two-person acceptance (2026-12-06):** CAM 1/MIC 1,
`t1-6a175ad957a5a582`, a 43.292 s window (2727.5–2770.79 s on asset 1);
`clipgen speakers` maps speaker_0 right and speaker_1/2 left at confidence
1.0. The portrait plan pans the 9:16 window on the diarized turns (33 keys,
a hold key plus a ramp key at each boundary; a short interjection returns to
the still-open turn), the 16:9 alternate keeps the source, and both renders
pass the `cam` check with AAC mic audio. Sampled frames keep the right
speaker at 1.5/6.7/42.9 s and the left at 0.5/20 s.
The wide camera is the slate, so the pan is proven on CAM 1 only;
`subject-in-frame` remains the window-level CV check (cover stays
unverifiable), and `--angles` still applies the keyed crop to the first span.

**Clipgen port handoff** is `docs/clipgen-port.md`. `nile mcp` and async job-event push are
shipped. This file is the design/roadmap; the README is the user-facing
how-to. Keep it in sync as milestones land.

**Post-M5 additions:** transparent crop/scale masking and the offset effect
(lower tracks show through); a TUI effects panel with one effect per kind,
in-place editing, and a sticky aspect lock; percent speed input (the model
keeps the rational rate); transition retiming (`--frames/--dur/--percent`,
the `x`/`X` frames form, `r` for a rate); LUTs remain CLI-only in the panel;
per-sequence audio post (normalize/fades) exported once after the final mix
at 48 kHz, with TUI/protocol settings parity;
the media pool preserves its selection, preview clock, and insert cursor
across toggles; the CLI/TUI were split into modules and `Document` pairs the
project with its history; project state (history, clipboard, transcript and
analysis state, proxy/black cache) lives in `.nile/<project-id>/`, with an optional
directory default in `.nile/config.json` (`nile default`).

## Milestones

| # | Scope | Status |
|---|---|---|
| **M0** | Workspace, `probe`/`trim` (cpu/vaapi/qsv/copy), frame-accuracy (PSNR) | ✅ `2d854b3` |
| **M1** | EDL model, project file, media pool, timeline ops, graph compiler v0, export by content | ✅ `e30d1b4` |
| **—** | `demo.sh` playground + clippy cleanup | ✅ `100acdc`, `dac81c4` |
| **M2** | TUI + mpv monitor + vim nav + instant preview + `r` + `:cmd` + `nile edl` | ✅ `344291a` |
| **M3** | Editing for real | ✅ done |
| **M4** | Multi-track + separate audio tracks | ✅ done |
| **M5** | Transitions (`xfade`/`acrossfade`) + per-clip effects + proxy cache | ✅ done |
| **M6** | Export scheduler (3 lanes), segment-parallel, `nile bench`, presets, resume+cache | shipped (scheduler opt-in) |
| **Pre-merge** | Engine readiness for clipgen: sequences, protocol, time maps, annotations, keyframed effects, render reports, analysis jobs | ✅ done |
| **M7** | GUI (Tauri+WebCodecs or libmpv) | someday |

### M3 — shipped (beyond the original scope)

- **Model:** segment model; project v2; media pool; ops — trim in/out
  (+ripple), split, delete (gap/ripple, by id/index),
  extend_edge/extend_gap_tail/head, absorb_outward, paste/paste_ripple
  (clip **or** gap), insert_gap, merge-on-delete; frame-topology undo
  sidecar **v4** storing the pre-edit playhead.
- **TUI:** full keymap; **extend mode** (clip & gap head/tail, material-wide
  bounds, `e` replace / `E` ripple, opposite-end delete, leading-gap
  support, strip **overlay**); **media pool** taking over the info pane
  (asset list + probe metadata + monitor preview with full seek/frame/end
  nav, insert/remove/undo); bottom **keys** cheat-sheet + **message**
  panels; playhead anchoring; 0-based frames.
- **Verified:** ~140 tests, clippy clean, `./demo.sh` pixel checks, release
  installed.

## M4 — multi-track + audio (shipped)

- **Model:** tracks are an ordered list of `Track { kind, muted, segments }`;
  helpers `track(ti)` / `video_tracks` / `audio_tracks` / `add_track`;
  validate requires ≥1 video track. Project **v3**.
- **Ops:** every track-resolving edit op is `*_on(project, track, …)`; the
  unsuffixed name wraps the first video track. A stale index returns
  `TrackNotFound` (never panics).
- **Sync ripple:** a length-changing edit on the first video track shifts or
  removes the same span on every other track; overlay/audio edits stay local.
  A transition boundary on another track skips sync with a notice. Multi-track
  edits record as one `Change::Tracks` entry.
- **Export:** one video track with no audio track keeps the classic concat
  path **byte-for-byte**; otherwise each track is padded to the timeline
  length and video layers composite bottom→top with `overlay` (upper gaps
  transparent `black@0.0`/`yuva420p`), audio sums with
  `amix=inputs=N:normalize=0`. Muted tracks are dropped.
- **TUI:** one row per track with a `v#`/`a#` gutter, active row
  highlighted; `t`/`T` cycle and `<N>t` jumps (digits stay vim counts);
  navigation, edits, and the monitor (active-track EDL) all follow the
  active track; `:track add video|audio · mute [N] · rm N`.
- **CLI:** `nile track ls|add|mute|rm`, `nile add --track N`,
  `nile edl --track N`.
- **Verified:** 183 tests, clippy clean, `./demo.sh` multi-track pixel +
  audio checks.

**Deferred:** linked a/v detach; a muted sole video track is a no-op in the
fast path. (The composite preview — layer `overlay` + audio `amix` in the
monitor — landed in M5 as a proxy span.)

## EDL (CMX3600) import — shipped

- **Timecode** (`time.rs`): `Timecode` + `parse_timecode` (colon or
  drop-frame `;`), `timecode_to_frames` (drop-frame skips 2/4 frame numbers
  per minute except every tenth), `frames_to_seconds`.
- **Parser** (`nle-core/src/edl.rs`): `TITLE:`/`FCM:`, event lines (reel,
  channel, transition, source/record timecodes), and `* FROM CLIP NAME:` /
  `* SOURCE FILE:` comments. Cuts only — dissolves/wipes error by event.
- **Build** (`edl.rs::build`): video events → video track 0 (record gaps →
  `Gap`; origin = the earliest event); one audio track per distinct channel;
  audio events whose reel + source match a video event are skipped as
  **linked** (the clip already carries that audio); source TC → file time
  via `--src-offset`.
- **CLI:** `nile import-edl FILE --media DIR [--fps] [--src-offset]
  [--map REEL=PATH]` — probes the directory, resolves reels/clip names
  (exact file/stem, then a unique substring), infers fps/size from the first
  event's asset, and refuses to clobber an existing project without
  `--force`.
- **Verified:** unit fixtures (cuts, drop-frame, gaps, linked audio) +
  `./demo.sh` (import → export → red/gap/blue pixels).

**Deferred:** audio-only EDLs; additive import into an
existing project. (TUI `:edl-import` landed with the action-parity work
below.)

## OTIO import + clip speed — shipped

- **OTIO import** (`nle-core/src/otio.rs`): reads a `Timeline`/`Stack`/
  `Track`/`Clip`/`Gap` document from `serde_json::Value`, dispatching on the
  schema *name* (the part before the `.`) — tags are versioned (`Clip.1`,
  `Clip.2`), so a tagged enum would break on a version bump. `nile import-otio
  FILE [--media DIR] [--fps] [--remap OLD=NEW]` resolves each clip's
  `ExternalReference.target_url`, probes it into the pool, and builds a
  multi-track timeline. Transitions/nesting are **warned**, never silently
  dropped.
- **Rate conforms:** Kdenlive emits **no `LinearTimeWarp`** — it writes the
  clip's `source_range` in *project* frames and the media's `available_range`
  in the *media* rate, so `speed = source_rate / media_rate` and source
  seconds = `frame / media_rate`. Validated on a real 26-min project (27
  clips: 26× 0.8008 + 1× 0.4004, total exactly 37538/24 s).
- **Clip speed** (`timeline/`): `Clip.speed` (rational, default 1); timeline
  duration = `(asset_out - asset_in) / speed`. `PROJECT_VERSION` → 4,
  `HISTORY_VERSION` → 7 (the `Atom` carries **exact** source times + speed, so
  undo/redo is bit-for-bit; an earlier frame-count form quantized source
  seconds and slowly drifted speed clips).
- **Editing:** timeline↔source deltas scale by speed
  (`checked_source_span`/`checked_source_edge`, or
  `Clip::source_at`/`timeline_offset_of`); a speed change **always ripples**
  (`set_speed` / `:speed` / `nile speed`, and the `r` key) and lands the new
  duration on the frame grid, storing the rate that fits (`source / duration`)
  with the source span untouched.
- **Repair:** `nile purge-stumps [--track N]` / `:purge` drops sub-frame stumps
  and snaps a drifted timeline back onto the frame grid (cumulative snap, so
  cuts stay within half a frame).
- **Export:** `setpts=(PTS-STARTPTS)/speed`, `atempo` (chained outside its
  range, e.g. 0.4× → 0.5 × 0.8008), source-span trim; the 1× graph stays
  byte-identical. Preview plays a speed clip from a rendered proxy (mpv's
  EDL has no rate).

**Deferred:** OTIO transitions/nesting; audio-only OTIO.

## Edit detect (`detect-edits`) — shipped

- **Detect** (`nle-ffmpeg/src/detect.rs`): one ffmpeg pass —
  `blackdetect` + `select='gt(scene,T)',showinfo` — parsed from stderr.
  `detect` (process) is split from `build_args`/`parse_log` (pure) so the
  parsing is unit-tested without spawning ffmpeg.
- **Reconstruct** (`nle-core/src/detect.rs`): raw cuts/blacks → exact,
  frame-snapped `Span`s (media/gap); adjacent gaps coalesce; sub-`min_shot`
  media folds into a neighbour. Pure, no ids.
- **CLI:** `nile detect-edits FILE [--list --threshold --min-shot
  --black-min --no-gaps --fps --video-only --force]` — a video track plus a
  matching split audio track, written with `save_and_reset_history`.
  `--append [--track N]` adds the shots to an existing project at the
  timeline end instead (audio mirrored onto the first audio track).
- **Verified:** pure unit tests + `./demo.sh` (red/blue/black/green file →
  detect → export → pixel checks; the black span returns as one gap). Also
  run on a 1.4 GB 1080p60 dailies `.mov`: 19 cuts + 2 gaps, including 3 s
  of leading black and a 0.2 s black flash that scene detection missed.

**Deferred:** matching shots back to pooled source
assets (frame fingerprinting) — a rendered file can't recover its sources,
only the cut structure. (TUI `:detect` landed with the action-parity work
below.)

## CLI/TUI action parity — shipped

- **The action catalog** (`nle-core/src/action/mod.rs`): one `Action` enum with
  explicit addressing (`--at` position, `--clip` id, `--seg` index — no
  hidden playhead) and one `run_action` executor over `Project` + `History`
  + the yank register. Three front-ends build the same values: TUI keybinds
  (high-frequency actions only), the TUI `:cmd` line (**every** action), and
  CLI subcommands (every action).
- **Range operations are in the catalog:** `DeleteRange`/`YankRange`/
  `PasteRange` back visual `d`/`y`/`p` and the range flags on `nile delete`,
  `yank`, and `paste`. The shared register may hold a range; normal `p`
  refuses it and `:paste --range` consumes it.
- **One grammar:** `Action::parse` is the `:cmd` syntax and mirrors the CLI
  flags (`:delete --at 3 --ripple` ≡ `nile delete --at 3 --ripple`), with
  `--at`/`--track`/`--clip` defaulting to the playhead / active track /
  clip-under in the TUI. `to_action` was the single CLI `Cmd`→`Action`
  mapping. Coverage tests walk `Action::slot`/`SLOTS` and fail if either
  spelling misses a variant — parity is enforced, not promised.
- **Shared session state:** the undo sidecar persists **both** stacks
  (`HISTORY_VERSION` 9), so `nile undo`/`nile redo` work across processes and
  on TUI-made edits; the yank register (`.nile/<project-id>/clipboard.json`) is shared —
  `nile yank` ↔ `yy`, `nile paste` ↔ `p`.
- **New CLI surface:** `nile trim-in|trim-out|split|gap|delete|yank|paste|
  extend|undo|redo`, range flags on delete/yank/paste, `remove --ripple`,
  `--at`/`--clip`/`--seg` addressing, and `nile show` segment indices.
- **IO commands in both:** `:export`/`:detect`/`:edl-import`/`:otio-import`/
  `:add` run in a worker thread (mpsc polled by the event loop) so the
  monitor keeps playing; the printing `cmd_*` functions became `*_work`
  functions returning a `CommandReport` (warnings + summary).
- **Extend routing moved to `nle-core::extend`** (`resolve_armed`,
  `armed_edge`, `plan_commit`, `commit_batch`): the shell's `nile extend
  --edge in|out --to T` commits under the same rules as the TUI's `e`/`E`.
- **Verified:** 284 tests, clippy clean, `./demo.sh` agent chain (split →
  `delete --clip` → `undo` → `gap` → `yank` → `paste` → `export`) with pixel
  checks and a register check.

- **The stored playhead** (`PROJECT_VERSION` 5): `nile seek T` / `:seek T` move
  a shared cursor — snapped to the frame grid, clamped into the timeline; the
  TUI opens there, re-saves its position after every edit, and flushes it
  ~1 s after the transport stops (plus on quit); a reload adopts the file's
  value. `nile show` reports `at N s`. Session state, not a catalog action (no
  history entry; `--at` stays explicit).
- **Shared-session concurrency:** the TUI adopts shell writes within a tick
  (project, history, register, playhead) and never writes over an unseen
  change; reloads wait for Normal mode.
- **Undo covers track and pool edits:** `Change::Tracks` makes add/mute/rm and
  `purge-stumps` undoable, `History::add_asset` makes imports (and an `add`
  that auto-imports) undoable (`HISTORY_VERSION` 10); whole-project
  rebuilds (`init`, EDL/OTIO/ATEM/detect) and `nile project migrate`'s
  pre-v40 history reset re-baseline.
- **Hardening pass:** an edge-case sweep and then an expected-behaviour sweep
  (hostile input first, then normal workflows asserted on *results*) found 18
  bugs — the CLI's SIGPIPE panic on `| head`, a register that pasted the wrong
  media, a timeline that wrapped negative on absurd input, sub-frame clips
  from `speed`, kind-mismatched exports, a byte-unstable project file, and a
  handful of misleading errors. Both sweeps are in the repo
  (`crates/nle-cli/tests/behaviour_*.rs`, `tests/hostile_*.rs`) and run under
  `cargo test`.

**Deferred:** `nile paste --from-clip` (the register covers it); TUI `:probe`.

## M5 — transitions, effects, proxy cache (shipped)

- **Transitions:** a real `Segment::Transition { id, dur, kind, a, b }` that
  **owns** both source sides (`TransitionSource::Clip | Black`), so it never
  dangles when neighbours change and positions stay a prefix sum. Each clip
  side gives up `dur` — clip↔clip shortens the timeline by `dur` (matches
  `xfade`: 10+10−1 = 19), clip↔black leaves it. Export blends with
  `xfade`/`acrossfade`; creation via `X` / `:transition`. Cuts only:
  `Dissolve` + `FadeBlack`. `dd`/`D` remove one and hand the frames it
  trimmed back to its neighbours (only when they still line up); `i`/`o`/`s`/
  `_` refuse. A neighbour's rate change retimes the side it owns — `dur` and
  the cut stay, the inner edge follows — so the seam never steps rate.
- **Effects:** a typed `Effect` enum (`Crop`/`Scale`/`Offset`/`Eq`/`Lut`) on
  `Clip.effects`, applied in the export chain after the retime and before
  the geometry normalize (so layers stay uniform for `overlay`); `:effect`
  creates them. Crop/scale are masks that reveal the tracks below; offset
  moves the picture to or past the frame edge. Undoable (`Atom::Clip`).
  `merge_pair` only joins clips with matching effects; a paste carries them
  over. (The TUI effects panel and one-per-kind editing landed post-M5.)
- **Proxy cache:** segments `edl://` can't express (effects, transitions,
  retimes, an off-sequence picture size — mpv would re-frame that one while the
  export scales it, so the framing would jump at a transition's edge)
  are rendered once into `.nile/<project-id>/cache/proxy/<hash>.mp4` and the monitor
  plays the proxy; the hash covers the segment + geometry + frame rate +
  each asset's path **and mtime**. The render puts the segment on its own
  track and reuses the export graph compiler, so there's no second
  filter-graph to drift. A proxy is capped at a **1280-px long edge** for a
  long sequence (a short one keeps its canvas so a slow move never shimmers),
  prefers the platform hardware encoder with one CPU `ultrafast` retry, and
  `RENDER_VERSION` 12 abandons older full-res entries. A long proxy-needed
  segment or composite span renders in **6 s windows**, playhead first, and
  the monitor loads a ready EDL (ready windows + black gaps) after each
  window, so playback starts after the first window instead of the whole
  clip; a paused monitor reloads only the playhead's window. Bare `nile edl`
  is the same windowed composite (`--track` stays the unwindowed debugging
  view). `RENDER_VERSION` needs no further bump: each window is an ordinary
  new clip hash.
- **Continuous preview audio:** mpv restarts its audio chain when an EDL entry
  switches source files; measured worst-case stalls were ~410 ms at gap/proxy
  edges. When the EDL has a gap or proxy entry, the monitor renders the whole
  timeline's mix once into `cache/audio/<hash>.m4a` (keyed by audio content,
  ignoring split ids/seams), adds it as an external audio track, and lets the
  raw/proxy video EDL switch without pulling the audio clock down. Pure
  raw-cut timelines keep the instant path.
- **Waveform overview:** an active audio track gets a waveform row from cached
  low-rate peaks under `cache/wave`; peaks are keyed by asset path + mtime and
  mapped through clip source spans/speed. Rendering is pure once loaded.
- **Composited preview:** mpv plays one source per EDL span and can't blend or
  mix, so a window where another unmuted track is audible — a second video
  layer under an overlapping clip, or a separate audio track — is rendered as
  the export's own composite (video `overlay`ed, audio `amix`ed) over that
  span, cached, and widened to contain any transition whole (a partial
  crossfade isn't expressible). Elsewhere the monitor stays on raw sources:
  with opaque clips, fall-through *is* `overlay`. Bare `nile edl` prints the
  composite the monitor plays; `--track N` still previews one track.
- **Cache pruning:** each project has its own cache; it only grows (every trim,
  retime, or effect mints a new hash), so `nile cache prune [--days N]
  [--dry-run]` / `:cache prune` deletes that project's entries older than N
  days (default 30), by mtime — which is the
  render time, since a hit does not touch it. Explicit: nothing sweeps on open
  or on a timer; a pruned proxy simply re-renders. Only `<hash>.mp4`,
  `<hash>.mkv`, `<hash>.m4a` (and a crashed render's temp) are candidates, so
  `cache/black/` is never touched. Audio masters live in `cache/audio/` and are
  pruned by the same command.
- **Verified:** unit tests + real ffmpeg runs — a dissolve reads a ≈50%
  blend, `eq` desaturates at `saturation: 0` and darkens with `brightness`,
  `nile edl` renders and references the proxies, and a 50%-scaled overlay's
  composite proxy matches the export at ≥40 dB on sampled frames
  (`tests/monitor.rs::the_monitor_source_is_the_composite_proxy`).

**Deferred:** thumbnails / waveforms; OTIO transitions; direct `i`/`o`
trimming of a transition's own span (retime it with `x`/`X`,
`--frames`/`--dur`/`--percent` instead).

## M6 — export scheduler, presets, bench (shipped; scheduler opt-in)

- **Presets (shipped):** `preview` = hardware H.264 6M (VideoToolbox on
  macOS, VAAPI on Linux) with CPU fallback;
  `balanced` = libx264 fast CRF 22; `max` = libx265 medium CRF 20.
  `--encoder`/`--crf`/`--encoder-preset`/`--bitrate` override.
- **Bench (shipped):** `nile bench [--runs N] [--preset T] [--parallel N]`
  writes to a temp file and reports wall time/effective fps.
- **Scheduler (shipped, opt-in):** `--parallel N` splits at cuts and
  transition midpoints, renders chunks concurrently, stream-copies the video
  and encodes audio once at the final mux. It uses one encoder unless segment
  durations and source in/out points are frame-aligned (the serial graph
  rounds sub-frame spans, which chunk trims cannot reproduce). Auto stays
  single-worker because local x264/VAAPI benchmarks showed no gain.
- **Resume/cache (shipped):** chunks live in
  `.nile/<project-id>/cache/export/<hash>.mkv`; completed chunks survive a failed
  run and are reused. `cache prune` ages both proxies and export chunks.
- **Deferred:** auto-enabling multi-lane scheduling on a workload where a
  local benchmark shows a win; this machine's x264/VAAPI short exports did not.

## Visual selection (shipped)

- `v` selects whole segments on the active track; motions extend the range.
- `d` deletes the selected range as one undo step; `y` copies it into the
  shared yank register; `p` pastes it at the playhead, splitting the clip or
  gap under it when needed; `V` narrows to one segment.
- Range delete restores a boundary transition's surviving handle; blends
  wholly inside the range disappear with it. Deleting a clip or gap beside a
  blend removes the blend too and restores the other side. Paste inside a
  transition is refused.
- `DeleteRange`/`YankRange`/`PasteRange` are catalog actions, so the CLI and
  `:cmd` grammar reach them as `delete|yank --from-seg A --to-seg B` and
  `paste --range`.
- Pasted clips/transitions get fresh ids; edge gaps fold into existing gaps.

## Per-track waveforms (shipped)

- Every unmuted audio-bearing track (including video-embedded audio) gets a
  waveform row under its track; the active track stays brighter.
- Timeline windowing counts each waveform row, so a short panel shows fewer
  whole tracks rather than clipping one.

## Timeline viewport (shipped)

- `+`/`=` zoom in, `-` out, `z` toggles fit / one-frame zoom;
  `Ctrl-b`/`Ctrl-f` pan.
- Zoom is anchored on the playhead and follows seeks, playback and edits.
- Max zoom is one frame per column; fit shows the whole timeline.
- Zoom, scroll, the active track, and pool source marks are saved in
  `.nile/<project-id>/view.json` and restored on the next session.

## Pool keyframes (shipped)

- `J`/`K` seek the pool preview to the next/previous video keyframe.
- The probe runs on a worker (packet flags first, keyframe-only frame scan as
  a fallback) and is cached under `.nile/<project-id>/cache/keyframes/`, keyed by
  source path + mtime. Audio-only assets and files with no keyframes report
  that instead of seeking.
- The strip marks cached keyframes with `·`; the metadata pane shows the
  count (or a probing state).

## Pool thumbnails (shipped)

- The selected video's metadata pane shows a cached half-block truecolor
  thumbnail, extracted on a worker and letterboxed into the available cells.
- Frames live in `.nile/<project-id>/cache/thumbs/<hash>.rgb`, keyed by source path
  + mtime, and are pruned with the other caches.

## Pool source marks (shipped)

- `i`/`o` set source in/out at the preview clock; `I`/`O` seek to them and
  `x` clears them. Marks are frame-snapped, keyed by asset id, and saved in
  `view.json` across restarts.
- `enter` inserts the marked source range; with no marks it inserts the whole
  asset. The strip shows the marks and the metadata pane shows the range.

## Import picker + async import (shipped)

- `a` in the pool opens yazi as a multi-file chooser
  (`--chooser-file`/`--cwd-file`); without yazi it falls back to `:import`.
- `:import PATH|DIR …` parses quoted paths, expands `~`, expands a directory
  to its immediate media files, and probes on a worker with progress.
- A batch import is one undo step; the last new asset is selected in the pool.
- **Deferred:** remember the last import directory across restarts; extend Tab
  completion to the other path-taking commands; add yazi preview/key hints;
  revisit fzf as an alternate picker (yazi is the current one).

## Pre-merge — clipgen engine readiness (done)

`~/clip-generator` (live-show ingest → transcript/CV mining → angle/crop
planning → feedback cases → verification) merges into nile as a **domain
toolkit** on top of the engine, not as a second pipeline. The engine work
lands first so the merge is a port, not an integration. The port is ongoing;
`docs/clipgen-port.md` records the surface, gaps and a first vertical case.

**Merge-ready means:** one project with several sequences, source↔timeline
time maps and first-class annotations; an analysis job runs through nile and
caches its results; a deliverable renders with a report that maps output
frames back to the edit; all of it is reachable over a revisioned protocol
shared by the TUI and agents — with no clipgen code present.

### 0. Workspace, revisions, fixtures

- Split the binary: `nle-protocol` (request/response/event types + client and
  server, serde only) and keep the TUI in `nle-cli` for now. New domain
  crates later: `nle-analysis`, `nle-director`. Keep the dependency freeze:
  no async runtime, blocking stdio/socket threads suffice.
- `Document` gains a monotonic `revision`; model mutations (edits, asset/track
  changes, undo/redo) bump it, but playhead-only saves do not. History entries
  carry `{ actor, label, at }` provenance. This is the substrate for protocol
  compare-and-swap and human/agent review.
- `fixtures/` + a golden harness (landed): a synthetic 2-cam show
  (`cam_a.mp4`/`cam_b.mp4`, mic, ATEM log, tiny Resolve EDL/OTIO) with a
  normalized golden project, video-track EDL, frame count and sampled PSNR,
  wired through `crates/nle-cli/tests/fixtures.rs` and `cargo test`.
- `nile-protocol` and `nile serve` (stdio and socket) are wire-complete: one catalog
  action per apply (one undo step), rational `from`/playhead times, `hello` +
  `PROTOCOL_VERSION`, response-before-events, a 64 MiB line cap, and
  single-source `wire_catalog!` generation. The handler owns CAS, saves,
  playhead, and events. Steps 1 (sequences), 2 (protocol) and 3 (time
  maps/groups) have landed; steps 4–6 landed the annotations, render/analysis
  contract and toolkit hooks.
- **Order within step 0:** revision + provenance, the `nle-protocol` wire,
  `nile serve`, and fixtures are done. Steps 0–3 are complete. These
  are breaking format changes: close any live TUI before testing and rebuild
  old projects.

### 1. Sequences (done)

- `Project { media, sequences, active }`; `Sequence { id, name, fps, video,
  tracks, playhead }`. Output settings move onto the sequence so a 16:9 and a
  9:16 deliverable (later a lesson) can coexist; project version bump.
- History is sequence-scoped (`histories: BTreeMap<SequenceId, History>`), so
  undo never mixes sequences. Actions stay unchanged: sequence is session
  scope, resolved like the active track (`--sequence`, TUI switch, protocol
  param).
- `Sequence.origin = Root | Derived { from, spec }` and a manual-edit counter;
  snapshot derive and regeneration landed on the CLI, protocol and
  `:sequence`; the spec records explicit fps/video/preset overrides so a
  refresh keeps them. A copy derived before preset recording has no such key
  and follows the source's tier on refresh.
- Canvas presets are named sizes (`16x9`, `9x16`, `1x1`, `4x5`, `4x3`) on
  `sequence add/derive --canvas`; like `video`, they set the output size and
  do not fit the content.
- Sequence **fit** (`stretch`/`contain`/`cover`, project v22) maps each clip
  layer to the canvas: contain pads (transparent on an overlay), cover
  centre-crops. `sequence add/derive --fit`, `sequence fit ID FIT` and the
  `sequence.fit` wire method; a non-stretch fit forces the monitor proxy.
- Export takes a sequence; proxy/export caches key per sequence.
- Landed: v16 projects with shared media, media groups and annotations, v23
  per-sequence histories with
  grouped batches, `nile sequence ls|add|use`, `:sequence`, and `--sequence`
  on `show`/`edl`/`export` (it reads another timeline without switching). The
  protocol resolves the sequence in step 2 (`sequence.*`). A TUI switcher
  (`S`, bare `:sequence`/`:seq`) lists sequences with origin/fps/size/fit/
  audio details, switches through the shared `select_sequence` path, and
  prefills add/derive/regenerate; `:sequence ls` keeps the one-line list.
- **Gate (met):** demo + EDL/OTIO builds `sequences[0]`; two sequences with
  different sizes export; the TUI switches and undo is isolated; a derived
  copy refreshes from a changed source, keeps its overrides, and refuses a
  dirty copy without `--force`.

### 2. Protocol (done)

- NDJSON JSON-RPC over `--stdio` or `.nile/<project-id>/session.sock`; methods are
  the action catalog plus reads (`project.show`, `timeline.edl`), jobs,
  sequences and media: `action.preview`, `action.apply` (batched),
  `undo/redo`, `sequence.*`, `media.*`, `job.*`.
- Landed: `sequence.*`, `media.*`, typed client helpers, the
  golden/action-slot contract tests, batched `action.apply`
  (`Change::Group`, history v19), the preview diff/warnings reply, the
  socket/single-writer lock, and TUI attach (`Session::open`). `job.*` moves
  with the render milestone.
- Deferred: an attached `:import` probes each path twice (the worker, then
  `media.add`), so a large batch can freeze the TUI and hold the server mutex;
  fix with probe reports on the wire or a worker-side client.
- `action.preview` applies a batch to a cloned `Document` and returns the
  diff + warnings; `action.apply` is atomic and returns the new revision.
  A mismatched `base_revision` is a typed conflict with `{expected, actual}`;
  `action.preview` returns the diff.
- `nile serve` is the single writer when open; one-shot CLI stays file-based;
  the TUI attaches to the server. Events: `project.changed`,
  `sequence.changed`, `job.progress`, `job.changed`, `playhead`.
- **Gate (met):** protocol contract tests with golden JSON; the action
  slot-parity test walks the protocol; the socket lock refuses a second
  server and stale clients get a typed revision conflict.

### 3. Time maps + media groups (done)

- `TimeMap` in `nle-core`: exact rationals, piecewise linear, gaps and
  trimmed spans; `map`, `inverse`, `compose`, `map_range`. Property tests for
  round-trip and boundary exactness.
- `MediaGroup`: the ordered parts of one logical recording (MIC 1 01..N,
  CAM 3 01..N) with per-part offsets; a map resolves group time to
  `(asset, file time)`. This is the multi-part support the importers and
  every analysis consumer need.
- Importers emit maps alongside clips from the start; `nile show --json --maps`
  exposes the mapping so it is exercised, not dead code.
- Landed: `TimeMap`, `MediaGroup`/`MediaPart`, project v16, validation,
  `MediaGroup::asset_map` + `Project::group_time_map` (timeline → file →
  group), `nile show --json --maps` (per-track/asset maps plus `group_maps`),
  and importer grouping: `nile import --group NAME FILES…` adds the assets and
  the group as one undo step, `nile group ls|rm` lists and removes groups
  (history v19), and `import-edl`/`import-otio --group NAME=FILE,…` create the
  same ordered groups from explicit parts.
- **Gate (met):** group → timeline → `(part, seek)` → back is exact; a wall
  time inside a trimmed gap maps to "no media"; the multi-part fixture
  round-trips through `show --json --maps`.

### 4. Annotations (shipped)

- `Annotation { id, sequence, kind, anchor, payload, provenance, status }`;
  `Anchor = Source { group/asset, time } | Timeline { range }`.
  Kinds: `Note`, `Expectation`, `Marker` (a title makes it a chapter). Large
  derived data
  (transcripts, CV) stays in a content-addressed analysis store referenced by
  range/hash, never in `nile.json`.
- Timeline-anchored annotations remap with the same span transform as clips
  on trim/split/ripple/paste, recorded in the undo `Change`; source-anchored
  data survives edits for free.
- Expectations are typed payloads (`cam`, `cropStable`, `workInFrame`,
  `subjectInFrame`, `wordsComplete`, `absent`, `noSliver`, …) evaluated
  against a render report. Protocol + TUI add/list/resolve; provenance shows
  human/model/analysis.
- Landed: source- and clip-relative timeline notes and markers (project v16,
  history v23), `nile annotation add|ls|rm|resolve` (including `--timeline`),
  `:note`, and the additive `annotation.list` method. Timeline anchors follow
  trims/splits/ripples, a split re-anchors, and undo restores dropped notes.
  Expectations landed with project v17: `nile annotation add --expect
  cam|crop-stable|work-in-frame|subject-in-frame|words-complete|absent|no-sliver
  --timeline …` writes the typed payload, and `nile annotation check --report
  FILE [--sequence N] [--id N] [--json]` evaluates it against that export’s
  report (0 pass, 1 fail or unverifiable, 2 error). The protocol
  (`annotation.check`) and TUI (`:annotation check`) share the same seam. The
  transcript store landed as `.nile/<project-id>/analysis/transcripts/t1-…`:
  `nile analysis import` and the protocol's `analysis.add` fill it, and
  `words-complete --transcript` checks whole words against it. The subject
  check landed with project v19 (see §6 for `analysis detect` and the
  out-of-process detector contract). Chapter markers landed on the same
  `Marker` kind: `nile annotation add --marker [TEXT] --timeline …`,
  `:marker [TEXT]|ls|next|prev`, the ◆ marker-row glyph, and `]`/`[` to step
  between chapters in the TUI.
- **Gate:** ripple/split/trim/undo move timeline annotations while source
  annotations stay put; a note round-trips through the protocol and is
  visible in the TUI.

### 5. Render: keyframed effects, audio post, reports, jobs (shipped)

- `Effect::Crop` gains keyframes (`x`, `y`, `h`). The renderer groups passes
  by constant `crop_h` (closed rung set), animates position with a filter
  expression, snaps pass bounds to the frame grid and splits at camera cuts;
  proxy hashes include the keys. `demo.sh` gets a pixel check.
- Audio post becomes sequence settings: loudness normalization, speech-safe
  fades, PCM joins with one AAC encode at the final mux (the chunk scheduler
  already has the join discipline; reuse it here).
- `RenderReport { sequence, revision, output, fps, frame_count, frame_map,
  segments, windows, code }` beside the output or under
  `.nile/<project-id>/renders/`. The frame map maps output time back to
  sequence/source — the basis for notes on a delivered file.
- Jobs are persistent, observable and cancellable, with progress events and
  retained reports; the TUI job list becomes the real queue.
- Landed so far: `RenderReport` v2 beside each export (piecewise frame map,
  topmost video, blends both sides, chunk windows, plus the render's `fit`
  and `canvas` so CV checks read the geometry the export used) and `nile
  report FILE [--json]`, which `nile annotation check` also consumes
  (expectations evaluated over the frame map); `Effect::Crop` is a window with
  keyframes
  (project v16, history v23): x/y animate, w/h interpolate per frame, and height rungs
  are authoring-only. A crop pass ramps x/y over its authored key range but
  renders only to `render_end` (the clip duration). A left cut keeps the key
  list and renders to the cut, so its frames match the un-cut export for every
  pre-cut frame (guarded by `a_split_matches_the_uncut_render_at_30fps` and
  its 24 fps sibling). A split/trim-in advances a crop `origin` (project v23,
  history v27) instead of rewriting keys; the renderer evaluates the authored
  line on the project frame lattice, so every post-cut frame matches the
  un-cut render for any cut (guarded by
  `a_second_arbitrary_cut_matches_the_uncut_render`). Keyframe easing landed
  (project v24, history v28): `--ease linear|smoothstep` shapes the move
  ending at a key, linear stays byte-identical, and the renderer expands the
  same authored frame lattice. The keyed pass graph
  scales/pads its crop window directly onto the output through the sequence
  fit (`contain`/`cover`), so a portrait window fills the deliverable instead
  of being centre-cropped out of a source canvas; keyed crops now supersample
  the source at 2×, downscale with lanczos and densify size changes per frame,
  so `RENDER_VERSION` 12 abandons older proxies. **Audio post** is
  per-sequence
  `AudioSettings` (project v18, history v24): `nile sequence audio --normalize/--fade-in/--fade-out`,
  with TUI and `sequence.audio` parity; one-pass `loudnorm` at -16 LUFS/
  -1.5 dBTP/LRA 11 plus clamped programme fades, applied once after the final
  mix at 48 kHz. Chunked export defers the chain to its final mux: chunks
  render plain PCM, the chunk hash ignores the settings (a fade/normalize
  change reuses them), and the joined programme is shaped and AAC-encoded
  once. Jobs also landed: `nile serve` owns durable
  `.nile/<project-id>/jobs/<id>/` records, snapshotted at submit
  (`job.submit|list|get|cancel|remove` on protocol v5, revision CAS,
  one-at-a-time FIFO, startup recovery, cancel, retained reports, `nile job …`
  and the TUI `:jobs` panel). Landed: `nile job prune --keep N
  [--older-than DAYS]` / `job.prune` (terminal only, finish-then-created
  order, ids never recycled, a partial pass reports removed and failed ids)
  and a startup sweep of hidden `.name.jobN.ext` temps named by terminal
  records. The normalize chain scrubs loudnorm's non-finite silence output (a
  present-but-silent stream) before fades. Live job-event push shipped for
  `nile serve` (`nile job watch`). Known gap:
  explicit EDL/OTIO `--map`/`--group` non-UTF-8 paths (CLI import and the
  `--media` scan are guarded).
- **Gate (met):** a keyframed crop export is frame-exact and its report maps a
  moved note to the right frame; a cancelled job leaves no deliverable and its
  report records the snapshot revision.

### 6. Analysis sampling + sidecar contract (external products and frame evidence landed)

- Landed: `nle-ffmpeg/src/sampling/` — `FrameSpec`/`AudioSpec`, packed
  RGB24/PCM, and a `SampleCache` keyed by version + params + canonical source
  + size/mtime, with offline lookup and atomic raw+meta writes.
  `docs/pitfalls/analysis.md` is the contract.
- Sidecar landed: `nile analysis analyze` samples through
  `.nile/<project-id>/cache/analysis`, spawns the hidden `nile analysis-analyzer`
  over NDJSON, and stages/validates products under `analysis/products/`
  (`a1-…`); the bundled mean-luma analyzer proves the contract.
- Landed: per-frame times and exact source-frame index requests (at most 96
  per request; a request naming a frame past the media end is refused), sampler
  byte/frame caps, and `nile cache prune` coverage for `cache/analysis` plus
  abandoned staging (products are never swept). Subject boxes landed:
  `nile analysis detect` samples a grid and runs an out-of-process detector
  (bundled colour test double, or an absolute `--analyzer`), products carry
  normalized millionth boxes on a `SampleGrid`, and `subject-in-frame` maps
  each output frame through the report to the product grid and the clip's
  visible window. `Effect::geometry` is the export's own source/canvas
  tracker, so static crop+scale+offset compose into both `subject-in-frame`
  and `work-in-frame`; a keyed crop's window is scaled/padded directly onto
  the output, so `work-in-frame` treats it like a full-bleed clip (nothing to
  judge) while `subject-in-frame` keeps the source-space window for a pan.
  `cover` is modeled for static `work-in-frame` (centre-crop intersection,
  one canvas pixel); `subject-in-frame` stays unverifiable on cover. Audio levels
  landed: `nile analysis analyze-audio` samples through
  `cache/analysis` and the bundled analyzer writes per-window RMS/peak
  (millionths of full scale, all channels aggregated) as an `audio_levels`
  product under `analysis/products/`; sidecar protocol 4 and a 250 000-window
  sampling cap. External products landed: `PRODUCT_VERSION` 2 adds
  `ProductResult::External {schema, data}` (plain schema, 16 MiB canonical
  payload, hashed like every product; a v1 product is rejected cleanly) and
  protocol 4 adds the `external` task. `analysis.run {asset, input, task,
  params?, analyzer}` samples frames or audio and stores the allowlisted
  analyzer's own payload (the child must advertise the task; `bundled` is
  refused); `analysis.list|get` carry/return the schema and payload without
  interpreting it. Frame evidence landed: `nile frames --out DIR` writes
  cache-backed numbered PPM stills plus a JSON manifest (exact times, indices,
  geometry, source signature), capped at 1000 frames / 256 MiB (the sampler ceiling) and refused
  before sampling; no wire method, no new image dependency.
  Project v25/history v28 (v25 adds the per-sequence audio source). ML stays
  out of process and out of the Rust dependency graph.

### 7. Toolkit hooks (after the core)

- Snapshot derived sequences landed (`sequence derive --from N --name NAME
  [--size WxH] [--fps RATE]`, CLI/protocol and `:sequence derive` in the TUI;
  expectations copied, origin records overrides) and batch render jobs landed
  (`nile job batch --output-dir DIR [--sequence ID]...` queues one
  `job.submit` per sequence at one revision, deterministic
  `sequence-<id>.mp4`; duplicates/unknown ids/existing files refuse before
  any submit, `job.submit` refuses an existing output or one a non-terminal
  job owns by canonical whole path when present (else parent + name), publish
  is no-replace (atomic hard link, or a staged complete copy renamed after a
  last-moment check), and a zero-queued failure removes only the directory
  components it created). Per-sequence default export presets landed
  (project v20: `Sequence.export_preset`, `nile sequence preset ID TIER`,
  `sequence add/derive --preset`, `sequence.preset`, `nile export`/`job
  submit`/`job batch` fall back to the sequence tier, `:sequence preset`).
  Regeneration from a changed source landed too: `sequence regenerate ID
  [--force]` / `sequence.regenerate` refreshes a derived snapshot, reapplies
  the recorded fps/video/preset, gates manual edits and resets the target
  stack; protocol v5 is unchanged and the spec is a JSON value, so
  regeneration adds no project version bump of its own.
- Marker/chapter annotations in the TUI (landed: `--marker [TEXT]` on
  `nile annotation add`, `:marker [TEXT]|ls|next|prev`, and the ◆ marker-row
  glyph); transcript and text-based editing build on annotations + time maps
  later.
- `nile mcp` landed as a thin MCP stdio adapter over the in-process serve
  handler (nine read/edit tools, revision CAS with `project_show` refresh,
  owner-`mcp` lock, `Agent("nile-mcp-editor")` provenance); job submit stays deferred.
  Live job events landed for `nile serve`: an `EventBus` plus one writer
  thread per connection pushes `job.progress`/`job.changed` as they happen
  (bounded per-connection queue; request-path remove/prune still ride the
  reply; a queued cancel is broadcast so a watcher wakes), and `nile job watch
  ID` follows one job. The history log landed too: `History::log()` derives a
  per-sequence undo/redo view, `history.list` (protocol 5, additive) is a
  read, and `nile history`/`:history`/MCP `history_list` share it with actor
  and timestamp. The TUI `:jobs` panel still polls; next candidates are that
  live consumer, MCP job submit, or Resolve import/export.
- Import completeness landed: additive `--append` EDL/OTIO import (kind and
  mute state preserved, ids renumbered) and audio-only EDL (empty video track
  plus audio; `--size WxH` supplies the export canvas). Multi-part grouping
  landed in step 3.
- The clip expert's first vertical slice landed in `experts/clip`: a
  deterministic transcript-run picker compiles a kit intent (derived 9:16
  sequence, one pasted clip, crop and a `cam` expectation), a separate human
  approval runs `nile intent approve`, then the expert applies through the
  kit, exports a preview job, runs `annotation.check`, and writes
  `reports/intent-<id>.json` under its workspace. No LLM, CV, select/crop port
  or ingest yet; the kit gained the read/analysis/job/undo wrappers it needed.

### Non-goals before the merge

No ML, CV/selection/crop **policy**, LLM calls, show-folder assumptions,
"social" concepts, course features, titles or nested sequences in `nle-core`.
Those belong to the toolkit on top; keeping the core generic is what makes the
merge modular.

### Order and merge gate

Workspace/revisions/fixtures → sequences → protocol → time maps and media
groups → annotations → render (keyframes, audio, reports, jobs) → sampling
contract → toolkit hooks. The engine is merge-ready (async job-event push now
shipped). Resume the clipgen port from `docs/clipgen-port.md`: port ingest,
planners and cases against the protocol and prove parity with the existing
renders in `fixtures/`.

## Timeline filmstrips (shipped)

- Video tracks get a two-row truecolor strip under the clip row when
  `Ctrl-t` / `:filmstrip` is on (off by default). The rows need the live
  preview: `--dump` never shows them, and enabling there is refused with a
  notice. In the media pool `Ctrl-t` toggles them without touching the insert
  track, and `:filmstrip` is view-only — it keeps the pool (and the asset
  preview) open.
- Strips are 64×4 RGB sprites sampled across each clip's source span, cached
  under `.nile/<project-id>/cache/filmstrip/` and extracted on a worker. They show
  raw source frames; effects are not baked.
- Extraction decodes the clip's source span; very long spans can be slow.
  Keyframe-only sampling is a possible later optimization.

## Structural pass (2026-11-28)

- `project/`, `cli/`, `preview/` and `tui/` are module trees
  (`project/*`, `cli/*`, `preview/*`, `tui/{run,persist,helpers,state}.rs`);
  public paths and the CLI/`:cmd` grammar are unchanged.
- `analysis/`, `cmd/import/`, `cmd/schedule/`, `cmd/project/`, `serve/`,
  `jobs/`, `proxy/`, `session/`, `expect/`, `timeline/`, `document/`,
  `edit/{history,clip,trim}/`, `graph/`, `sampling/` and the
  long test batteries are module trees, split domain-first; every Rust file
  is now under 800 code lines.
- `#![warn(missing_docs)]` is on `nle-core`, `nle-ffmpeg` and `nle-protocol`;
  the `nile` bin has no undocumented public surface.
- `scripts/line-budget.sh` caps new Rust files at 800 code lines (blank and
  `//` comments excluded); after the split burn-down no Rust file is
  grandfathered, and `AGENTS.md` is ratcheted at 250 total. CI
  and both check modes run it.
- `scripts/docs-paths.sh` rejects docs that name a missing repo path
  (`crates/...`, crate-relative modules, globs, fenced examples) against
  tracked files; PLAN.md is exempt as a roadmap. `check.sh` and both CI jobs
  run it, with a temp-fixture `--self-test`.
- `scripts/check.sh --quick` is the per-slice gate (fmt, shellcheck, clippy,
  rustdoc, tests, headless); the full gate, with release/install/demo, is
  still required before pushing/merging. The `behaviour` battery is fourteen
  `behaviour_*` targets so a slice compiles only its part.
- Fixture media is content-addressed under a shared root
  (`$NILE_FIXTURE_MEDIA_CACHE` → `$XDG_CACHE_HOME/nile/fixtures-media` →
  `$HOME/.cache/nile/fixtures-media`) keyed by the recipe plus the
  ffmpeg/ffprobe versions and build configurations; a `<key>.lock`
  single-flight shares one encode across worktrees. Per-binary templates stay
  under `$CARGO_TARGET_TMPDIR/nle-fixtures/<key>` (media key + project/history
  formats + shared media path + `nile` binary stamp + template recipe hash).
  `Sandbox` copies instead of re-encoding.
- The monitor's composite proxy is pixel-checked: `tests/monitor.rs` compares
  the proxy `nile edl` hands the monitor with the exported composite
  (62.9 dB; corner/centre composition asserted). A retime now keeps crop keys
  on their source frames (new/old, not old/new).

## Adjustment layers (2026-12-22)
`T-20261222-adjustment-layer` adds `Segment::Adjustment` (project v33 / history v36): a transparent, asset-free video segment whose shared `Effect` stack grades the composite of unmuted video tracks below its own track over its span (geometry resolved on the output canvas; base black, upper tracks/own segments unaffected). `:adjustment add`/`nile adjustment add` creates an empty stack by frames or duration; `--clip`/TUI `x`, keyframes and nudges share the clip/adjustment id space; splits keep keyed effects time-aligned with a fresh right-half id, while speed/extend/same-track transitions refuse typed. Any adjustment forces the multi-track graph (static/keyed passes on the composite with a transparent stand-in); the monitor forces composite spans/proxies; report mapping skips it and OTIO export warns as a lossy gap. `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32→v33 and resets pre-v36 history; no-adjustment projects render byte-identically.
## Linked A/V and multi-cam pairs (2026-12-26)
`T-20261213-linked-av-pairs` adds optional `Clip.link` ids (project v34 / history v37): `AddLinked`, `Link` and `Unlink` catalog actions; linked trims, ripple deletes, speed changes, splits and range ops map by timeline position across distinct tracks as one undo entry, base sync skips link members, and unlinked exports stay byte-identical; `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32/v33→v34 and resets pre-v37 history.
## Mattes (2026-12-27)
`T-20261210-mattes` adds `Effect::Matte` (project v35 / history v38): a keyed soft elliptical alpha window (x/y/w/h/feather percentages of the current picture; feather is % of the radius) rendered with ffmpeg `geq` preserving prior alpha; any matte forces the multi-track export/proxy graph with a black base so unmasked areas reveal lower tracks or black, `:effect matte`/CLI/TUI `m` share the catalog, invalid bounds refuse, and OTIO export records it as a lossy effect; `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34→v35 and resets pre-v38 history.

## Image/bitmap matte (2026-12-27)
`T-20261227-image-matte` adds `Effect::ImageMatte` (project v36 / history v39): a keyed discrete luma mask image path rendered through a tagged `movie`/`gray`/`scale` + `split`/`alphaextract`/`blend=multiply`/`alphamerge` subgraph that preserves prior alpha and YUV colour, forces the multi-track black-base path, takes the proxy cache with path/mtime hashing, is CLI-only in the TUI like LUT, and appears as lossy OTIO `image-matte`; `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34/v35→v36 and resets pre-v39 history. `T-20261227-image-matte-options` adds `ImageMatteChannel` (`luma` default/`alpha`) and `invert` to `Effect::ImageMatte` and its discrete keys (project v37 / history v40): `nile effect image-matte --path FILE [--channel luma|alpha] [--invert]` (also keyed `--at`) reads alpha via `format=rgba,alphaextract` or luma via `format=gray`, applies `negate` when inverted, preserves prior-alpha composition, and TUI key forms edit path/channel/invert while static add/edit stays CLI-only; `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36→v37 (v36 image mattes gain luma/non-inverted defaults) and resets pre-v40 history. `T-20261210-nested-sequences` adds `Segment::Sequence(NestedSequence)` (project v38 / history v41): a segment references another sequence id with an exact trim window in the parent segment id space; validation rejects self/missing/cyclic targets and out-of-child windows, clamping spans the sequence table children-first, existing trim/split/ripple/delete/yank/paste/undo paths carry `Atom::Sequence`, rendering/export/preview/proxy refused typed on introduction (`CompileError::NestedSequence`); export flattened by `T-20270101-nested-flatten-export`, preview/proxy flattened by `T-20270101-nested-flatten-preview` with recursive child-dependency cache keys while render reports map nested spans via the flattened view with full root-to-leaf provenance (report v4) and CV checks resolve colliding ids through it, `Timeline::slice_range` rebases keyed clip origins on trimmed heads like trim-in so flattened render and CV keyframes agree, no_sliver merges sibling windows by owning leaf sequence/clip id, TUI draws a blue nested band, show/sequence summaries count direct nested spans, OTIO import deliberately warns on nested Track/Stack, and OTIO export deliberately keeps nested segments as typed lossy same-length gaps (strict refuses naming the nested segment); `nile project migrate` rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37→v38 and resets pre-v41 history.

## Verifiable edit loop and linked edit hardening (2026-12-23–2026-12-31)
The 2026-12-22 audit ledger (S00–S21), the 2026-12-23 `T-20261217-verifiable-edit-loop` plan (Stages 0–4: `T-20261223-verifiable-evidence-bundle`, `T-20261223-verifiable-review-queue`, `T-20261223-verifiable-perception-catalog`, `T-20261223-verifiable-flagship-certification`, `T-20261223-verifiable-benchmark-mcp`), the 2026-12-30 ledger (89 findings, nine remediation slices) and the fresh 2026-12-31 ledger (85 findings, 13 fix slices plus CI follow-ups) are closed with 0 open findings and green CI on `026bbc95`; Stages 0–4 landed evidence bundles, the TUI review queue, bounded look/listen + expectation catalog, clip certification and the public 2-cam benchmark + read-only `nile-mcp` bridge, while framing, selection tightening and judge sheet policy landed.
The 2026-12-25 structure audit remediation (`T-20261225-structure-audit-remediation`) split stores into `nle-store`, made the MCP split explicit, pinned macOS CI, split hotspots and fixed fixture/benchmark defaults; text-based transcript editing (`T-20261210-text-based-editing`) and visual select-mode mouse drag (`T-20261210-select-mode-drag`) landed; matte CV coverage (`T-20261227-matte-cv-coverage`) added tracked ellipse masks, keyed matte checks and unverifiable image mattes. Also complete: the text tool, keyed-effect stack, clip-expert canvas-space reframe, preview stream, static/linear audio normalization, `nile project migrate` and the macOS Rex monitor pane (every effect kind carries optional keyframes/origin; crop composes as a canvas-space stack effect with fit-aware placement in clip plans; checks resolve keyed stacks and cover fits per frame).
Linked transitions/blends (`T-20261227-linked-transitions`) added link-mapped add/edit across video members, audio gap compensation, linked effect fanout and blend-aware delete/range restoration; linked gap-layout trims (`T-20261227-linked-gap-trims`) added per-member gap preflight, common snapped edge trims and mismatch refusal; linked speed audio-gap reconciliation (`T-20261227-linked-speed-gap`) added transition-duration-derived audio trims, gap deltas and reclaimed-neighbour repair; right-only linked audio transition gap alignment (`T-20261227-linked-right-audio-gap`) reused covering clip-left seams without shifting the clip, grew black-left fade gaps, and kept speed/retime trims and gaps aligned; unlinked-clip speed beside a linked transition (`T-20261227-unlinked-speed-linked-transition`) reconciled linked audio trims/gaps and right-only gaps while mismatched layouts refuse; multi-cam unlinked speed (`T-20261228-unlinked-multicam-speed`) retimed linked video peer transitions while linked audio reconciles; blend far-edge insert hardening (`T-20261228-blend-edge-insert`) re-anchored trailing clip-to-black fade inserts to clip pre-roll (typed refusal without pre-roll, owned fade refusal) instead of invariant panics.
