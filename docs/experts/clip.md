# Clip expert

## Clip selection

`clipgen run` is the normal one-command pipeline (prompt/selection → applied
derived sequences, `--propose-only` to stop before apply); the human reviews
the timeline in nile and leaves notes, while nile renders/exports later.
`clipgen select` is the model-driven miner; `plan`/`propose`/`run` read its
`selections/selection.json` when present and fall back to the deterministic
run picker only when no selection exists or `--no-selection` is passed.

- The transcript is grouped into whisper-style lines at a 0.8 s pause, then
  annotated with total-second timestamps and `[silence Ns]` marks. Chunks are
  overlapped (10 000/600 by default, overlap capped at half a chunk) so a
  sentence on a boundary is visible to at least one call.
- The miner is `opencode run` with `--format json --title clipgen select
  [--model M] --agent general -- <prompt>`; the prompt tells it not to use
  tools, rejects filler/reaction lead-ins ("Okay, so…", "This is great…",
  "It is.", "And …") and asks it to open on the first substantive instruction,
  and to answer with `{"clips":[...]}`. The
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
  edges (a padded start that lands inside a spoken sentence expands back to
  that sentence's head instead of opening mid-thought; the deterministic
  picker applies the same guard), then trims leading reaction/filler sentences
  back to the first substantive sentence; rechecks the minimum after an asset
  clamp, drops overlapping candidates, caps the list, sorts by time and assigns
  `clip_01` ids. `--drop-pauses` (refused with `--no-composite`) splits a span
  at internal pauses of at least 1.5 s into composite moments, keeping outer
  padding and skipping any split that would leave a piece under 4 s. With
  composites allowed, a composite that overlaps a kept single wins when it
  brings a moment outside that single (the narrative join outranks the single
  it reuses); a composite wholly inside a single is still dropped. A
  composite moment keeps its model end when the containing transcript line is
  more than 10 s away, so a 50 s line cannot swallow the rest of the lesson.
  A selection is data, not an approval gate (`approved` is always `false`).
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
  `crop`. The landscape alternate reframes any span whose picture differs from
  the sequence aspect — a 4:3 source into 16:9 is a 75% height window, and a
  vertical camera into a landscape show is the 31.64% case — with a
  target-aspect window instead of stretching it. The planner authors only the
  canvas-space `Crop` window; `crop_plan`/`reframe` then append fit-aware
  placement: an `Offset` centers the cropped picture box on the canvas (the
  fit viewport is centered), and a `Scale` sizes it to the fit's viewport —
  `cover` keeps the centered target-aspect viewport with resampling headroom,
  `stretch` fills the whole source canvas non-uniformly so stretch later maps
  the window without distortion. Identity placement effects are omitted, and a
  landscape reframe whose inherited source fit is `contain` derives a `cover`
  sequence instead (contain pads a differing aspect and can never fill it).
  Keyed derived parameters are sampled on the frame lattice and simplified
  piecewise-linearly with a bounded tolerance; the authored `Crop` keys remain
  the source of truth for `crop`, `crop-stable` and audit.
- With `--turns FILE` (diarized `start`/`end`/`speaker` rows) and `--frames`
  (faces carrying `mar`/`mouth_motion`; `python/ml/visual_cv.py` emits them
  and `nile frames` supplies each row's `t`), `plan`/`propose` score each
  speaker's side per turn on both signals with one shared normalization
  range. A speaker's own consistency/margin sets confidence; a weak second
  speaker is never forced opposite, and duplicate seat claims keep only the
  stronger evidence (the loser is `unknown`). Below the confidence floor the
  face camera is not steered by seat: face spans re-angle to a covering work
  camera showing visible work (or stay put without one). Above it a per-turn
  timeline holds and pans the face window seat by seat: each boundary gets a
  hold key on the outgoing seat and a ramp key arriving on the newcomer's
  first frame. A short interjection returns to the still-open longer turn
  when it ends, and a run of one seat coalesces; zero-length turns and turns
  overlapping the window by under 100 ms are ignored, and the longer turn
  owns a shared start. Without a usable turn timeline the dominant side
  places a static window; turns map through the asset's shared
  `group_start - file_start` part offset, or a group-less program's unique
  base-clip `clip_start - asset_in` origin. Parts or origins that disagree
  leave the crop unsteered. `--subjects FILE` supplies show-level seats (or
  they are derived from `--frames`); `--speakers FILE` supplies the
  show-level map; `--speaker-pin SPK=SIDE` pins a side.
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
  `vivid`/`subject`/`material`, `sharp`, `luma3`, plus
  `faces[].mouth_motion`/`mar` for speech activity; `luma3` must be three
  finite numbers), a pumping crop window (luma sigma over 12) re-angles to the
  steadiest covering camera, unusable work spans re-angle to a work camera
  that shows material, face holds where every visible face looks off-camera
  re-angle to a work camera, a
  face-camera span moves its silent pieces (with `--turns`: gaps of at least
  1.5 s split and speech fragments under 0.5 s are ignored) to a work camera
  showing visible work; without turns it checks median landmark MAR, then
  mouth motion over the span, and a work cutaway opening on an empty frame
  shifts to the first visible work frame (`--face-cam` defaults 1). A span
  with no sampled rows for the face camera is left as planned: a gap is
  missing data, not an empty shot. Without `--turns`, a span with no
  face-activity samples (or fewer than three) is also left as planned; with
  `--turns`, speech turns alone decide speech/silence even when face activity
  is absent.

- `nile sheet --asset ID --start T --end T [--cams 1,2] [--columns N]
  [--width PX] [--height PX] [--cam CAM=FILE] [--timestamps] --out IMAGE`
  builds the contact sheet on the nile side (one row per camera, at most 12;
  one column per sample), either from the project's `CAM n` groups or explicit
  `--cam` rows. `--timestamps` draws a small built-in-friendly clock label
  (`0.0s`, `duration * column / columns`) in each cell's top-left corner; the
  unlabelled sheet is unchanged. The clip expert never spawns ffmpeg; this is
  the image `--judge-sheet` consumes.

- `clipgen plan --camera-decisions FILE` applies a decision file after the judge
and **before** crop planning, so the crop keys regenerate for the pinned
camera: `{"windows":[{"from":S,"to":T,"cam":N}]}`. A span is changed only when
more than half of it overlaps a window. See `docs/experts/jev.md` for the
camera-window generator and its measured caveats.

- `clipgen plan --angles --judge-sheet IMAGE [--judge-sheet IMAGE ...]
  [--judge-cams C1,C2,...] [--per-cam FILE] [--frames FILE]
  [--work-cams C1,C2] [--face-cam N] [--judge-model M] [--judge-bin PATH]
  [--judge-columns N] [--crop-target material|motion] [--overhead-split]
  [--material-view] [--judge-agent A] [--judge-timeout SECS]
  [--directives FILE]` sends that prepared contact sheet to `opencode run`
  and plans the reply exactly like a fixture. `--judge-columns N` (default 3) must match `--columns N` on
  `nile sheet`; the prompt lists the exact clip-relative times `duration * c / N` for those columns so the judge can
  cite beats against the same clock as the labels (build with `--timestamps` so the image is self-describing too).
  It states the sampling interval and density (<=2.5 s dense, <=6.0 s moderate, >6.0 s sparse; stills, never video),
  asks for phrase-boundary or clear column-change cuts, holds through phrases with >=2 s spans and no A-B-A flapping,
  and gives >8 s moments with >1 judged camera at least ceil(duration/10) spans (min 2). Repeat `--judge-sheet` once per composite
  moment (order matters); a count mismatch is refused, and a single-span pick takes one sheet. Without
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

See `docs/experts/jev.md` for the selection-review measurement.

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

See `docs/experts/jev.md` for the suitable/unsuitable judgments and the
measured selection and feedback results.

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
`m` marker mode writes them: it follows the playhead, `a` pauses to add a
sequence-level marker title, and Enter retitles the marker at the playhead. A
titled marker is the feedback payload; a bare marker is a traditional edit
marker and is skipped by `feedback`. It infers a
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
  `sequence` and `sources`, and crop nudges also carry the containing shot's
  `asset`, source `start` and source `end`). `--case ID` re-distils only those cases' entries
  and keeps the other cases' entries in that sequence; `--drop-case ID`
  removes that case's provenance from every entry; an entry left with no
  sources is dropped, while a hand-written one stays. A drop id with no
  matching provenance is a no-op. A note naming one
  camera pins it from the note to the end of that clip; a "stay on the
  speaker/host" note pins the face camera; "avoid cam N" excludes it (the
  leftmost avoid phrase wins). A note inside a timeline gap maps to source
  through the next clip's in-point minus the remaining gap; a single-cam pin
  can carry a crop side ("cropped to left side person"); "briefly cut to cam N
  here … then back to cam M" makes a 2 s N pin followed by an M pin to the end
  of the containing clip; "more before this"/"middle of a sentence" moves the
  window start back to the previous sentence head from the stored transcript.
  A timing/other note ("start with…", "trim the end", "end early") moves the
  candidate start/end to that source time before planning, never below one
  frame; a note whose clock asset is not the candidate does not apply.
  Source-time camera pins, window trims and cutoffs attached to a sequence
  derived from the active source sequence apply when re-planning that source
  (their source windows still bound them to the clip). A cut-off/clipped note extends the end to the
  containing transcript word's end (a no-op when the picker's padding already
  ends past that word). A crop note with "crop here", "anchor", "on the
  subject" or "follow the subject" records a measured anchor at that source
  time; with a `--crop-analysis` subject-box product the follow curve's
  nearest measured x (within 2 s) is pinned there, without one the anchor is a
  no-op. Scale/shift nudges apply only inside the note's containing shot source
  range (entries on one shot coalesce, separate shots stay separate), so a
  re-plan never reshapes a neighbouring shot; a leading prohibition is ignored,
  a contrast after a comma ("not to the right") is not a second direction, and
  "overcorrected too far right/left" reverses the named direction. Notes naming several cameras ("cam 2 or 3"), mixing both
  timing directions, negating a cue, or resolving to no correction are listed
  as `unresolved`. `--corrections` resolves like `--directives` (caller path,
  then workspace, auto-load with no flag); `plan` trims the candidate first,
  then overlays the pins on the judge and deterministic paths when angles run,
  a pin wins over avoid, and avoid re-angles to the lowest non-excluded
  covering camera. Pins need `CAM n` project groups;
  entries are tagged with their sequence, so a write regenerates only that
  sequence's pins/avoid/window/cutoff/crop/crop anchors (`--replace` drops
  every sequence's entries).

The loop is then `clipgen inspect` (read-only project/media/transcript/selection
summary) and `clipgen run` or `clipgen certify` (or `clipgen select` + `plan
--directives directives.json`, plus `--corrections`; live judge treats rules as
authoritative). `run` proposes, previews the evidence bundle, applies directly
into derived sequences and records both; `--propose-only` stops after proposal.
`certify` runs inspect -> propose with expectations -> review evidence
(read-only, all expectation verdicts pass, diff/refs present) -> apply ->
run/certification records (`runs/<id>.json`, `certifications/<run id>.json`);
failures name the stage/reason. `clipgen status` reads runs/intents/cases/selections.

- `clipgen audit --plan FILE [--words FILE] [--subjects FILE] [--face-cam N]
  [--rendered FILE [--source FILE --source-start T] [--probe-fps R]
  [--project FILE] [--nile BIN]]`
  audits one plan: entry/exit lead/tail, words clipped at the window edges and
  sentence-onset checks (needs `--words`), crop windows spanning an angle cut
  or a sliver, scaled windows, and CAM1 windows that miss every seat from
  `--subjects`. Camera checks need `CAM n` in the asset names; each pasted
  angle's static or keyed canvas-space window is audited inside its own span
  (the fit-aware `Offset`/`Scale` placement does not change which source
  window is shown). A window that keeps one axis full is target-aspect, not a
  scale. It prints
  `findings`, `entry_exit`, `crop_windows` and `checked`. With `--rendered`,
  `nile frames --file` samples the export and the audit adds a `media` object:
  duplicate-frame runs, pumping measured **inside each shot** (cut points come
  from the plan's video pastes), and, when `--source`/`--source-start` are
  given, the mean absolute luma difference against the source window.
- `clipgen cv --project DIR --asset NAME --start T [--duration D] [--fps R]
  --out PATH [--sheet PATH] [--cam N] [--width N] [--height N]
  [--face-model FILE] [--landmark-model FILE] [--python BIN]
  [--cv-script FILE] [--nile BIN] [--frames-dir PATH | --keep-frames]
  [--allow-no-faces] [--crop-analysis HASH]` samples one pooled video window
  through `nile frames`,
  runs `python/ml/visual_cv.py --frames-dir` (YuNet, else Haar; an explicit
  `--face-model` must load), and writes the per-frame rows `plan --frames`,
  `subjects` and `speakers` read. Each row also carries `motion`
  (`x`/`y`/`frac`), the centroid of changed pixels across consecutive
  samples, plus `luma3` (left/centre/right mean luma) and `vivid`/`material`/`pale`
  work-region centroids (saturated objects; warm/skin columns for the hands;
  bright neutral workpieces such as white petals and paper). When faces are on, each face also carries
  `mouth_motion`: mean absolute luma change in the aligned lower-face
  mouth/jaw ROI against the previous sampled frame; `speakers` scores both
  signals and keeps whichever separates that speaker's turns more
  consistently. `--crop-analysis HASH` merges a fresh `subject_boxes`
  product's face boxes into `subject` rows at the sampled source times (the
  same product `plan --crop-analysis` votes on); a wrong kind, another asset
  or a stale product is refused. `plan --crop-motion
  --frames FILE` slides the 9:16 window with the work instead of a static
  centre crop; a manual crop nudge or `--crop-analysis` still wins.
  Behaviour depends on the camera's role:

  - **Face camera** (`--face-cam`, default 1): never pans. It holds the
    tracked subject box, or the detected face on the diarized speaker's side,
    for each turn and **cuts** at the turn boundary (a one-frame move). Hand
    gestures and the changed-pixel centroid cannot drag this camera.
  - **Work cameras** (`--work-cams`, default 2,3): frame a balanced work
    zone: each active hand cluster (left/right material at least 0.5% of the
    frame) gets one vote regardless of area, a vivid work object (at least
    3%) adds one, and pale material is only a fallback without hand/vivid
    work. A measured `subject` region still outranks this zone. The target is
    median-smoothed with two-sample lookahead so a shot starts on a stable
    target; a drift under 4% of source width is ignored, the subject may
    drift inside the middle 60% of the crop, a move persists 0.7 s (2.5 s
    when reversing) and stays 1.5 s apart, then slides over 0.75 s.
    `--crop-target motion` still follows changed pixels explicitly.

  Keys are rebuilt per pasted span from that span's camera rows; face turns
  apply only to the face camera. On a non-contiguous composite moment splice
  the shorter neighbouring span switches to another covering camera (visible
  work first, restricted to `--judge-cams` and scored usable cameras when
  given) when both sides share a camera, avoiding a same-shot jumpcut. Rows
  that carry only luma/activity
  (no `vivid`/`material`/`subject`, faces or `luma3`) do not drive the visual
  backstops: absent data is not an empty shot, and re-angling every work span
  to the face camera would collapse a judged multicam plan to one shot. `--out`/`--sheet` are workspace-relative;
  the sheet goes through `nile sheet`. The optional backend is
  `python/ml/requirements-cv.txt` plus the YuNet and 68-landmark ONNX models;
  pass `--face-model`/`--landmark-model` when they are not beside the script.
  A sidecar reporting `facesAvailable:false` is refused unless
  `--allow-no-faces`; scratch PPMs
  are deleted unless kept. Rows carry `cam`, `t`, `luma`, `luma3`, `activity`,
  `vivid`/`material` and `faces` (`x`/`w`/`yaw`/`mar` with the landmark
  model); `subject` is added only with `--crop-analysis`, and `sharp` stays
  external, so the visual backstops run on the signals that exist rather than
  treating absent data as an empty shot. One invocation stamps one camera;
  run it per camera or use `subjects` for the show map.
- `clipgen verify --frames FILE [--hands 2,3]` scores per-frame CV rows of a
  rendered clip (`cam`, `t`, `faces[].x/w/yaw`, `vivid`/`subject`): a face row
  passes when a face at least 8% wide is fully inside the 9:16 window (an
  off-camera gaze is flagged separately), a hands row passes on visible work
  and is unchecked when the detector sees neither. Failure times are
  rendered-clip seconds, rounded to 0.1 s. It prints `checked`, `passed`,
  `unchecked`, `failures` and `score`. Sampling the render and the crop
  **target** (subject-tracking) check stay external; crop **stability** is
  nile's in-tree `crop-stable` expectation (it reads the authored plan, not
  pixels), and the brightness/pumping, duplicate-frame and rendered-vs-source
  scans stay with `clipgen audit --rendered`.

- `clipgen subjects --frames FILE [--face-cam 1] [--hands 2,3]` derives the
  show-level map from the same CV rows: stable face seats for every sampled
  camera (one `single` seat or a `left`/`right` pair, from variance-split
  clustering that survives a bridged pair) and a `vivid` work timeline per
  hands camera
  (`part`, `t`, `x`, `y`). It prints `version`, `seats`, `work` and `samples`;
  sampling the ISO files stays external.

- `clipgen speakers --frames FILE --turns FILE [--speaker-pin SPK=SIDE]` maps
  each diarized speaker to `left`/`right`/`off`/`unknown`: per-turn mouth
  activity (`mouth_motion` and `mar`) is scored independently, and the more
  consistent signal wins. Confidence is the weakest assigned auto speaker's
  own consistency times normalized margin; weak/conflicting evidence stays
  low-confidence (`unknown` seat when two speakers claim one side). A fully
  pinned map is trusted outright; a partial pin overlays auto without
  inflating confidence. Turns take a JSON array or JSONL (`start`, `end`,
  `speaker`).

## Clip preflight

`clip` derives a 9:16 sequence from a source sequence, so that source needs a
frame rate at export: a base clip added with `nile add` (or an import), a pool
paste of a video clip (the engine adopts the inserted clip's asset rate), or an
explicit `nile sequence add NAME --fps RATE` (then `nile sequence use ID`)
fills it. An audio-only insert still leaves it unset. Without a rate the intent
applies but its export fails inside the engine with "no frame rate set — add a
clip first".

`clip_expert::preflight` checks the **active** sequence in
`plan`/`propose`/`run` (they derive from it) and refuses with
`Error::NoBaseRate` ("the sequence has no frame rate; paste a video clip or set
its fps explicitly") before the intent is proposed or applied.

`clipgen seed` filters transcript words whose `end <= start` or that fall
outside the asset (reporting the count), so a real ASR transcript's few invalid
tokens do not sink an otherwise usable transcript. It accepts the expert
fixture shape or a clipgen `transcript.jsonl` (`--jsonl` + `--asset`).

## Clip audio

`clipgen plan`/`propose`/`run` compile **both** aspects from one candidate: the
9:16 crop is the primary intent work and the source-aspect plan is the
intent's alternate. One CAS transaction creates both sequences; `clipgen run`
applies them directly (or stops with `--propose-only`). Each aspect pastes the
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
plan payload (`clip.plan/8`) records aspect, track, assets, source/timeline
ranges and audio rate. The run record `runs/<id>.json` maps both aspects to
created sequence ids and reviewed evidence; `clipgen certify` also writes
`certifications/<run id>.json`. The review panel reports primary and alternate
counts, and `nile intent show` prints both action lists and payloads. Undo after
a dual apply reverses only the active (primary) aspect; reverse the alternate separately.

## Transcripts and diarization

`nile transcribe --asset <pooled video>
(--audio <file> | --audio-group <id>) [--ranges "START:END,…"] [--model REPO]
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
limits: turns are shape-validated but not duration-bounded.
`--audio-group`/`--ranges` and a `transcribe` serve request are part of the
command contract; full install and sidecar details are in `docs/transcribe.md`.

