# Annotations

Read before touching `annotation.rs`, the `Change::Annotations` path, or
`nile annotation`.

- **Annotations are notes, not rendered titles.** A visible title is
  `Segment::Text` on a video track (`docs/pitfalls/text.md`); annotations
  carry notes, markers and expectations only and never enter the render graph.
- **A source anchor is a media time, not a timeline position.** Trims,
  splits, ripples and paste cannot move it. Do not "helpfully" rewrite a
  source time when a clip moves.
- **A sequence anchor follows the edit's timeline span.** `Anchor::Sequence
  { time }` is the traditional point marker and chapter: it can sit on a gap
  or a blend and survives deleting the clip under it. A length-changing edit
  that ripples the base/synced timeline carries a typed `TimelineShift`
  (`Insert { at, delta }` or `Remove { start, end }`) from edit planning into
  `History::apply_shifted`; `reanchor_sequence` moves markers at or after an
  insertion, leaves `time <= start` put, shifts `time >= end` left (so `end`
  lands on `start`), and drops a marker strictly inside a removed span with a
  warning that undo restores. The insertion point is the edit's structural
  growth point (a gap absorbed into an existing gap grows at its old end, so
  markers shift from that old end rather than the raw `--at`). Deferred
  action batches apply each child's shift in action order so a batch's
  markers and undo stay consistent.
  Validation still only rejects a negative time (a marker beyond the old end
  shifts by the same formula); it has no clip ownership and no range form.
- **A timeline anchor is `{ clip, source }`, not a timeline offset.** Trims,
  speed changes, ripples and paste keep the same footage; a split re-anchors
  to the piece that owns the source; a deleted endpoint drops the annotation
  with a warning. The drop is recorded in the track change, so undo restores
  it. Adding or growing a blend also consumes the source from its neighbour,
  and a blend side has no anchor identity, so a note held in those frames
  drops with the same warning. A point is a frame reference (`[in, out)`):
  trimming away either edge drops it. A range endpoint is closed at the
  clip's tail, so a range can end on a cut: the start belongs to the
  following clip, the end to the preceding clip's tail. Creation supports
  points and ranges (`--to`); `annotation ls` resolves the span.
- **Ids are project-wide, the list is scoped by `sequence`.** `nile
  annotation ls` defaults to the active sequence; `--sequence N` reads
  another. Adding always writes to the active sequence's history, and
  removing/resolving an annotation from another sequence is refused
  (`EditError::AnnotationSequence`) rather than recorded on the wrong stack.
- **`:note` follows the edit scope: the active track's clip.** The monitor
  shows the composite, so an overlay can hide the clip a note anchors to;
  use `:annotation add --asset/--group` for an explicit source.
- **Validation is on every save.** A note needs non-empty text; a source
  time is half-open `[0, duration)` and a group time must resolve through
  `MediaGroup::group_time`. Removing an anchored asset or group is refused
  (`AssetInAnnotation` / `GroupInAnnotation`), never left dangling.
- **Action batches defer dropping until the end.** A protocol batch
  (`action.apply`/`action.preview`) keeps annotations fixed while its actions
  run, then validates once: a dangling timeline anchor refuses the batch with
  the annotation id and source/time unless an `AnnotationRetarget` in the same
  batch repairs it. Ordinary edits and the TUI still auto-reanchor/drop with a
  warning through `History::apply`. Retarget validates before mutating and is
  undoable; grouped batch undo validates once after all children.
- **One sequence's list is the undo unit.** `AnnotationsChange` carries
  `sequence` and only that sequence's before/after annotations, verified by
  exact equality; another sequence's edits cannot invalidate the stack.
  Resolving an already-resolved annotation records nothing, so undo does not
  step through dead entries.

## Markers and chapters

- **A marker is a `Marker` with an optional title.** There is no separate
  chapter kind: `AnnotationKind::Marker { text: Option<String> }` shares the
  annotation path with a note. A bare marker serializes as `{"kind":"marker"}`
  (the title is skipped when absent), so existing markers keep their shape.
  A point marker is sequence-level: `:marker [TEXT]`, marker mode's `a`, and
  `nile annotation add --marker [TEXT] --timeline --at T` build
  `Action::AnnotationAddSequence` (`Anchor::Sequence`). A range marker
  (`--to T`) keeps clip-relative endpoints through `Action::AnnotationAddAt`,
  so trimming follows the footage. `Action::AnnotationRetitle` replaces a
  note or marker's text; a blank marker title makes it bare, and a no-op text
  change records nothing.
- **Marker mode is a playhead-following lens, not a reduced keymap.** `m` or
  `:markers` lists the active sequence's markers; every Normal navigation key
  keeps its meaning, `↑`/`↓` select a marker, Enter jumps to the selected one,
  `e` retitles it, `a` composes a new title at the playhead, `x` removes and
  `c` resolves. A titled marker feeds `clipgen feedback`; a bare marker is a
  traditional edit marker. The timeline title carries the marker count, and
  the marker row draws `◆` at each point.
- **`:marker next|prev` are strict.** They seek to the next/previous marker
  **start** on the active sequence (`annotation_span`), not the current one,
  and leave the playhead put when there is none. The `]`/`[` keys call the
  same step. `:marker ls` prints the
  resolved timecode and title in playback order; points beyond the current
  end are listed but not stepped to. `ls`, `next` and `prev` are
  reserved as the first word of `:marker`; a chapter with one of those titles
  needs the catalog form (`:annotation add --marker TEXT --timeline --at T`),
  which has no such verbs.
- **The marker row draws `◆` at the marker's start** through the same
  `Viewport::col` as the playhead and verdicts; an off-viewport start hides
  like a check. On a shared column the priority is pass < marker <
  unverifiable < fail, so a pass never hides a chapter but a real verdict
  does.

## Expectations

- **An expectation is a typed payload, not a note.**
  `AnnotationKind::Expectation { expect }` wraps an `Expectation`
  (`nle-core/src/expect/`): the check and its tolerances live in the
  variant, so a note cannot grow a tolerance and a check cannot exist without
  one. It takes a **timeline** anchor only — a render span is what gets
  judged — so adding one on a source anchor and loading such a file both fail
  `Project::validate_annotation`.
- **Seven checks, one grammar.** `--expect` on the CLI and `:annotation add`
  builds the same `ExpectArgs` through `expect_from_args`; the CLI spelling is
  dashed, the model/wire spelling snake_case.
  - `cam --asset N | --group N` (exactly one) `[--tolerance-frames N]`
    (default 0): the topmost picture is that asset or group member.
  - `crop-stable [--max-move P] [--no-hold-size]`: the crop never moves faster
    than P percentage points per second (default 25) and, unless
    `--no-hold-size`, keeps its size.
  - `work-in-frame [--margin P]`: the visible picture keeps P% of the frame
    on all four sides (default 5). At each sampled output frame the clip's
    stack is resolved (`Effect::resolved_stack`/`Effect::at`, honoring each
    effect's origin); a clip carrying a crop/scale/offset composes through
    `Effect::geometry` in list order and projects through the report's fit
    (stretch/contain/cover); colour effects leave geometry alone, and a no-op
    chain (or a clip with no geometry effect) passes. A keyed crop is an
    ordinary canvas-space window; keyed `scale`/`offset` geometry resolves
    through the same tracker, and `cover` projects the resolved box through
    its centered viewport.
  - `subject-in-frame --asset N --product a1-… --label NAME [--subject-id ID]
    [--margin P] [--min-confidence F] [--tolerance-frames N]`: every detected
    box of that label (optionally one detector instance) with confidence at
    least F (default 0.0: every box the product retained) stays inside the
    clip's visible window with P% of the window on every side (default 5). The
    `a1-…` is the `analysis detect` product for that asset; the detector's own
    retention floor is set there with `--min-confidence`, while this flag only
    narrows what the check consumes. Evaluation maps each output frame through
    the report to its source time, then to the product's sample grid, so it
    checks the delivered picture rather than the clip plan. Missing box is a
    fail; blend frames, an out-of-grid frame and a product for another source
    are unverifiable. Each sampled frame resolves the clip's effect stack
    (`Effect::resolved_stack`/`Effect::at`, honoring origin) and projects the
    box through the same `Effect::geometry` tracker the export uses; a keyed
    crop, static geometry and keyed/static colour effects compose in list
    order, and the crop's canvas-space window drives the box (it needs the
    asset's probed frame size). Under `cover` it also reads `report.canvas`,
    intersects the projected visible picture with the fit's centered
    target-aspect viewport, and judges the box relative to that visible
    intersection; a missing canvas is unverifiable. Keyed `scale`/`offset`
    geometry is modeled the same way. It never samples a composite. Details:
    `docs/pitfalls/analysis.md`.
  - `words-complete [--min-coverage F] [--transcript HASH]`: without a
    transcript, F of the checked frames carry audio (default 1.0). With a
    `t1-…` hash, F of the relevant words must be whole: a trim, split or span
    edge that cuts a word fails it, and the transcript's asset must be shown
    in the anchored span (otherwise unverifiable). The words live in
    `.nile/<project-id>/analysis/transcripts/`; a missing or corrupt transcript is
    unverifiable.
  - `absent [--asset N | --group N] [--black] [--tolerance-frames N]`: none of
    that material appears; `--black` also refuses black frames and may stand
    alone ("nothing black"), otherwise one selector is required.
  - `no-sliver [--min-frames N] [--asset N]`: no visible run is shorter than N
    frames (default 2), optionally only runs showing that asset.
- **A check owns its flags.** `expect_from_args` matches the check name to an
  owned-flag table, so `--black` on `cam` (or `--margin` on `absent`) is
  refused, not ignored. Values are range-checked by
  `Expectation::validation_error` on add and on load, so a hand-edited
  `nile.json` gets the same message as the command line.
- **`crop_stable` is the one deliberate superset.** The CLI's `ValueEnum`
  offers only `crop-stable`; the `:cmd` grammar also accepts the model spelling
  `crop_stable`, because the check names are wire values there.
- **Selectors are uses.** `--asset`/`--group` must name pooled media on add and
  on load, and `nile media rm`/`nile group rm` refuse while an expectation
  names them (`AssetInAnnotation`/`GroupInAnnotation`) instead of leaving a
  dangling id.
- **A check is computed, never stored.** `evaluate` is a pure function of
  `(project, report, annotation)`; `check_with` loads the sidecar and the
  project's `AnalysisStores` (transcripts + products), then picks the
  annotations; the CLI, protocol and TUI share that seam (`cmd/check.rs`).
  `CheckOutcome` copies the annotation's `status`, so a `Resolved` expectation
  still runs, still fails, and prints `[resolved]`: resolving acknowledges a
  verdict, it does not waive it.
- **The sequence defaults to the report's.** An explicit `--sequence` that
  names another sequence is exit 2; an `--id` that selects no expectation is
  also 2 (a stale filter must not pass a gate silently). A crop,
  work-in-frame, subject, word or group check against a report whose revision
  differs from the project's is unverifiable ("re-export") — the report
  carries no effects or probes.
- **The protocol path is absolute.** `annotation.check` expands `~`, then
  refuses a relative path: the server's cwd is not the client's. The CLI and
  TUI read local paths directly.
- **TUI verdicts are session state.** `:annotation check --report FILE
  [--sequence N] [--id N]` logs the `format_human` lines and reuses the last
  (the summary) in the message line; the marks live in `App::checks` keyed by
  the report's sequence, cleared on reload and on any edit that changes that
  sequence. The marker row draws `✓`/`✗`/`?` at the span start through
  `Viewport::col`; the most severe wins (fail > unverifiable > pass).

## Transcripts

- **Content, not a name.** `Transcript` is one asset's word list in source
  seconds; `Transcript::hash` canonicalises the words and hashes the JSON to
  `t1-…`. The store is `.nile/<project-id>/analysis/transcripts/<hash>`; re-importing
  changed words makes a new address, while an old hash keeps naming exactly
  the old words (no silent substitution).
- **Import.** `nile analysis import --asset N FILE` reads
  `{ "words": [ { "text", "start", "end" } ] }` (exact rational source
  seconds), checks the asset and its probed duration, stores the canonical
  document atomically, and prints the hash. `analysis.add { asset, words }`
  is the protocol form and returns `{ hash }`; it writes analysis state, not
  the project (no revision, history or event).
- **Samples are not transcripts.** Frame/audio samples belong under
  `cache/analysis` and are disposable; transcripts and analyzer products
  belong under `analysis/` as content-addressed state. The sampling and
  sidecar contract is `docs/pitfalls/analysis.md`.
- **Check.** `words-complete --transcript HASH` requires each relevant word to
  be whole in one shown clip/transition side (trim, split or anchor-edge cuts
  fail), with the transcript asset actually shown in the anchored span. A
  point anchor, a missing/corrupt transcript, an absent/silent asset, or a
  transcript asset outside the span is unverifiable. Without a hash, the same
  check is audio coverage.

- **The check reads the render's fit/canvas, not the project's.** Both checks
  gate on `report.fit`; `work-in-frame` projects with `report.canvas` for
  `contain`/`cover`, and `subject-in-frame` reads it for `cover`, so a
  hand-edited `project.fit`/`project.video` cannot change the verdict at the
  same revision. `subject-in-frame` needs no canvas for `stretch`/`contain`:
  its window/box relation is source-space, so `contain` only letterboxes it.
  A `contain`/`cover` report with no canvas makes `work-in-frame` (and a
  `cover` `subject-in-frame`) unverifiable ("report carries no canvas;
  re-export") for static and keyed geometry alike; a keyed crop is a
  canvas-space window, not an output-picture shortcut.
- **Both checks model `cover`.** Cover scales to fill and centre-crops;
  `work-in-frame` maps the resolved geometry box (canvas pixels) through that
  scale/offset, intersects it with the canvas, and margin-checks the visible
  part (a box wholly in a cropped-away band leaves no picture and fails).
  `subject-in-frame` computes the centered viewport in source-canvas pixels,
  intersects it with the clip's visible box, and judges the projected subject
  box relative to that visible intersection. A resolved box is exact integer
  source pixels, so `work-in-frame`'s slack is one **canvas** pixel
  (`100/cw`, `100/ch`) — the fit's only rounding. `stretch` keeps its
  verdicts; `contain` shows the whole source and `work-in-frame` projects the
  geometry through the contain pad, so a margin kept on the padded canvas
  passes. `Effect::geometry` is effects-only; do not approximate by
  pre-cropping the source, because effects run before the fit (a zoom/offset
  moves the box the fit then crops).
