kind: ticket
status: done
area: transitions
branch: feat/adjustment-layer
parent:
blocked-by:

# Add an Adjustment Layer segment type

## Context

Effect stacks currently live only on media clips (`Clip::effects`). Grading a
whole composite or a range spanning several tracks requires applying the same
effects to every underlying clip, and there is no transparent, asset-free
segment whose effects act on the picture below it.

Add `Segment::Adjustment`, a video-only transparent segment carrying an effect
stack that applies to the composite of all unmuted video tracks below its own
track during its span. It reuses the existing typed `Effect` stack, keyframes,
nudging, effects panel and action/model path.

## Decisions (approved 2026-12-22)

1. **Semantics:** an adjustment layer is transparent and has no asset/picture
   of its own. Its effects apply to the composite of all unmuted video tracks
   **below its own track** during its span, in bottom→top layer order; tracks
   above it and other segments on its own track are unaffected. On the base
   video track it applies to the black canvas (consistent with transparent
   text over black). It is video-only and has no audio.
2. **Effects:** all existing `Effect` kinds, keyframe support and value nudges
   apply, including geometry (`crop`/`scale`/`offset`), `eq`, and `lut`.
   Geometry on an adjustment layer resolves against the output canvas because
   its input is the lower composite, not an asset.
3. **Creation/UX:** command-line creation only, like text (no new Normal-mode
   key): `:adjustment add --at T (--dur T | --frames N) [--track N]` and the
   matching CLI verb. Length is required; the new layer starts with an empty
   effect stack. TUI `x` over an adjustment layer opens the existing effects
   panel.
4. **Effect addressing:** reuse the existing id-addressed effect actions and
   their `clip` wire field for clips or adjustment layers (sequence ids are
   unique). `--clip N` / TUI effect panel work for either effect-capable
   segment; document the shared id addressing.
5. **Persistence/versioning approved:** adding the persisted segment/atom
   variants bumps `PROJECT_VERSION` 32 → 33 and `HISTORY_VERSION` 35 → 36,
   adds explicit `nile project migrate` v32 → v33, resets pre-v36 history, and
   updates the docs/version examples plus the `AGENTS.md` compatibility line.
   No protocol version bump and no `RENDER_VERSION` bump are expected; existing
   projects with no adjustment layer must keep rendering byte-identically.

## Model and editing

- Add `AdjustmentSegment { id: u32, duration: Seconds, effects: Vec<Effect> }`
  in `nle-core::timeline` and `Segment::Adjustment(AdjustmentSegment)`.
- Share the sequence-wide clip/transition/text id space; validate unique ids,
  positive duration, finite effect values, model effect ranges and
  keyframe-order/origin rules. Refuse an adjustment layer on an audio track.
- Add `Action::AddAdjustment { track, at, len }` with an `AdjustmentLen`
  (`Frames`/`Seconds`), matching text's length flags; register it in the catalog
  table/parser/CLI help/parity snapshots and wire samples.
- Extend effect actions (`AddEffect`, `RemoveEffect`, `ClearEffects`,
  `EffectKey`) and effect-panel helpers to resolve either a clip or an
  adjustment layer by id; keyframes are segment-local, validated inside the
  adjustment span, and use the same origin/range rules as clips.
- Segment lifecycle: trim in/out, ripple/non-ripple delete, yank/paste,
  register, base-track sync, undo/redo and history atoms. Allow splitting an
  adjustment layer: both halves keep time-aligned keyed effects and the right
  half gets a fresh id. Refuse speed and source extend (no media) with typed
  errors; refuse transitions that treat an adjustment layer as a same-track
  blend side. An adjustment layer may sit over transitions on lower tracks.
- `show`/report/TUI timeline: print and draw adjustment layers distinctly with
  id, duration, effect summary and a timeline style/badge separate from gaps,
  clips and text. OTIO export emits a lossy gap with an adjustment warning.

## Rendering and monitor

- Force the multi-track graph whenever an adjustment layer exists (the classic
  single-video concat path cannot apply effects to a composite).
- Compile video tracks bottom→top; when reaching an adjustment track, apply
  each adjustment segment's effect stack to the accumulated lower composite
  during that segment's span before overlaying higher tracks. Emit a
  transparent video silence stand-in for the adjustment track itself; base,
  muted-track and lower-gap cases follow black/lower-composite semantics.
- Support static and keyed effects over the composite stream, including
  geometry on the output canvas and multiple stacked adjustment layers.
- Preview/monitor: adjustment layers are transparent when choosing the topmost
  picture, but any adjustment span over lower video forces rendered composite
  spans/proxies so the monitor shows the grade. Update `composite_windows`,
  `composite_spans`, proxy/window planning, report source mapping and every
  exhaustive `Segment` match.
- Existing projects without adjustment layers remain byte-identical; adjustment
  export tests compare rendered pixels across spans and tracks.

## Plan

1. **Model/persistence/edit skeleton:** `AdjustmentSegment`, `Segment`/`Atom`
   variants, validation/invariants/id space, add/split/trim/delete/paste/yank/
   register support, effect-target resolution, project/history version bump,
   explicit v32→v33 migration, docs version updates and `AGENTS.md` line.
2. **Actions/parser/CLI/wire:** `AdjustmentLen`/`AddAdjustment`, parser,
   catalog row, CLI clap/help/README/docs, parity/wire snapshots, effect
   actions accepting adjustment ids; invalid/audio/refusal tests.
3. **Rendering/monitor:** multi-track adjustment composite emission, static and
   keyed effect passes, transparent track stand-in, preview composite/proxy
   spans, report/OTIO handling; graph/unit/behaviour pixel tests and byte-
   identical no-adjustment regression.
4. **TUI/docs/tests:** command-line creation smoke, `x` effects panel and
   keyframe/nudge editing on adjustment layers, timeline row/badge render,
   hints/help, `docs/pitfalls/transitions.md` adjustment section, README and
   CLI docs; full gate and review.
5. Keep the work in reviewable commits (model/actions/edit, renderer/preview,
   TUI/tests/docs) on one branch; no release bump in this slice.

## Acceptance

- [x] `Segment::Adjustment` persists through project v33/history v36, rejects
      old files, migrates explicitly from v32, validates ids/duration/effects
      and refuses audio tracks; existing projects without it are byte-identical.
- [x] `:adjustment add --at T (--dur T | --frames N) [--track N]` and the CLI
      verb create an empty adjustment layer; split/trim/ripple/delete/yank/
      paste/undo/redo work; speed/extend/same-track transition uses refuse
      cleanly; ids stay unique across segments.
- [x] Existing effect actions/panel/forms/keyframes/nudges address an adjustment
      layer by id and all effect kinds validate and round-trip, including
      keyframes and geometry on the output canvas.
- [x] Adjustment effects apply to the composite of lower video tracks over
      their span in bottom→top order, honor multiple/stacked layers, keyed
      passes, gaps/mutes/base black, and do not affect tracks above or own
      track segments; report/OTIO/preview/proxy behavior is covered by tests.
- [x] TUI `x` effects editing, timeline render/hints and command-line creation
      are covered; docs (`README.md`, `docs/cli.md`,
      `docs/pitfalls/transitions.md`, `docs/history.md`) and version/help
      snapshots are updated; full `scripts/check.sh` passes and review findings
      are fixed.

## Outcome

Implemented on `feat/adjustment-layer` from base `5fa920cf` in commits `d969b387` (core model/edit/actions), `86ef0f7e` (renderer/preview), `c047476c` (CLI/TUI/tests/docs), `fe51bf6b` (review fixes) and this ticket-closing commit:

- Project v33 / history v36 add `AdjustmentSegment`/`Segment::Adjustment`/`Atom::Adjustment` with shared clip/transition/text ids, validation, invariants, explicit v32→v33 migration and pre-v36 history reset; audio-track and sub-frame cases refuse.
- Lifecycle covers add, split (time-aligned keyed effects, fresh right id), trim (head key-origin shift), ripple/non-ripple delete, gaps, yank/paste, register, base sync, undo/redo; speed/extend/same-track transitions refuse with typed errors. Effects/keyframes/nudges address either target by shared id through the catalog, `--clip`, wire field and TUI `x`.
- Any adjustment forces the multi-track graph: static stacks apply through `Effect::chain` and keyed stacks compile frame-aligned output-canvas passes spliced onto the accumulated lower composite (fps-pinned before upper overlays), with transparent stand-ins, mute/gap/base-black semantics and byte-identical no-adjustment export. Preview forces Mix composite spans/proxies, report skips adjustment layers, OTIO emits a lossy gap warning.
- CLI `adjustment add` and TUI `:adjustment add` create empty-stack layers; timeline badge/style, info counts, hints/help, forms/keyframes/nudges and cut targeting cover adjustment layers. Docs and parity snapshots updated.

Review: first pass found four findings (keyed pass frame-rate pin, stale migrate help/module doc, cut-target precedence); all fixed in `fe51bf6b` and the follow-up review at `fe51bf6b` returned no findings.

Verification: `CHECK_SKIP_INSTALL=1 ./scripts/check.sh` on `fe51bf6b` passed budgets/standards/docs-paths/version/tickets guards, 17 + 47 Python script tests, clippy default+headless `-D warnings`, rustdoc `-D warnings`, **4,457 tests** (3,573 default + 884 headless; 0 failed/ignored), release build and demo pixel checks. Local shellcheck was unavailable and is left to CI.

Deferred: the pre-existing keyed-clip stack path (`crates/nle-ffmpeg/src/graph/stack.rs`) has the same missing `fps` pin after `setpts` as the adjustment path inherited; left unchanged to preserve no-adjustment export byte-identity, worth a dedicated follow-up slice with an export-frame-count test.
