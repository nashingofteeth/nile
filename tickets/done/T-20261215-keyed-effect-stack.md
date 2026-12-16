kind: ticket
status: done
area: crop-keyframes
branch: feat/keyed-effect-stack
parent:
blocked-by:

# Keyframe any effect in a clip's effect stack

## Context

Today only `Effect::Crop` carries keyframes (`CropKey`), and a keyed crop is
exclusive: `edit::add_effect_on` returns `KeyedCropExclusive` when a keyed crop
shares a clip with another effect, the renderer repeats the refusal
(`KeyedCropEffects`/`KeyedCropTransition`), and `subject-in-frame`/
`work-in-frame` refuse the same mix. The reason is architectural, not
mathematical: the keyed crop compiles through `keyed_crop_video`, a per-pass
graph that owns the whole clip and maps each crop window through the sequence
fit onto the output, while every other effect compiles through the single
`Effect::chain` filter chain. There is no path that applies an effect before or
after a keyed crop.

The user wants one general model instead:

- any effect kind (`crop`, `scale`, `offset`, `eq`, `lut`) is an ordinary
  stack entry that is **static by default** and can optionally gain keyframes;
- still **at most one effect of each kind per clip** (current replace-same-kind
  rule stays; no duplicate crops/eqs);
- **crop is treated like every other effect**: no keyed-crop-only path, no
  `KeyedCropExclusive`, no special "window is the output picture" reframe
  stage. Static and keyed crop share one canvas-space meaning (the window is
  the effect's parameters; keyframes animate `x`/`y`/`w`/`h`), and effects
  compose in list order.

Consequence to settle explicitly: the current keyed-crop path maps its window
to the output (`docs/pitfalls/crop-keyframes.md` calls it the reframe path),
whereas the static chain keeps the window on the canvas and fits the canvas at
the end. Treating crop like the others adopts the **static-chain meaning** for
both static and keyed crops. Existing keyed-crop plans (notably the clip
expert's portrait/landscape plans and the Kumquat deliverables) will render
differently; the clip expert planner/reframe plan must be adapted in a
follow-up ticket before this is treated as output-compatible.

## Acceptance

- [ ] Every effect kind has the same optional keyframe list and the same
  `at`/`ease`/parameter-snapshot shape; an effect with no keys is static, and
  adding a key to any effect works from the model, actions, CLI and TUI.
  Proof: `cargo test -p nle-core keyed_effect` (per-kind static/keyed
  resolution, interpolation, validation) and a TUI test adding a key to an
  `eq`/`offset` effect, not just a crop.
- [ ] Only one effect of each kind can be on a clip; adding/replacing the same
  kind keeps today's edit behavior, while different kinds stack in order,
  including a keyed crop beside `eq`/`scale`/`offset`/`lut`. Proof:
  `cargo test -p nle-core` cases for `DuplicateEffect`/replace-same-kind and
  `a_keyed_crop_composes_with_other_effects`; no `KeyedCropExclusive` error is
  reachable.
- [ ] A pure resolution helper (working name `Effect::at` or
  `EffectStack::at`) returns every effect's resolved parameters at a clip-local
  time, honouring each effect's authored `origin`; split, trim-in, head-extend,
  retime and paste keep every effect's keys anchored to the same source frames.
  Proof: `cargo test -p nle-core effect_stack` (`split_and_trim_keep_each_effect_keys_anchored`,
  `retime_scales_each_effect_keys_and_origin`, per-kind interpolation tests).
- [ ] The exporter has one stack compiler for static and keyed chains: no
  `keyed_crop_video`-only path, no `KeyedCropEffects` refusal; previews render
  at 1× and deliverables at 2× as today, passes are frame-aligned and PTS is
  contiguous, `RENDER_VERSION` is bumped, and the static no-key path stays
  byte-identical. Proof: `cargo test -p nle-ffmpeg` plus a
  `tests/behaviour_effects.rs` case rendering a keyed crop + keyed `eq`/`scale`
  and checking frame count, size, PTS max gap and pixels; existing
  `behaviour_fit`/keyed-crop fixtures either keep passing or are updated with
  the stated semantic change.
- [ ] `nile project migrate` migrates v28 → the new project version (existing
  `Crop.keys` become the generic keyframe shape; static effects gain no keys)
  and history version/reset policy is updated. Proof: `cargo test -p nile
  project::migrate` with a v28 fixture and the `nile project migrate` argv.
- [ ] `nile effect ... --at ... --ease ...` works for every effect kind and
  preserves the `:cmd`/CLI/action parity tests; the TUI effects panel and
  keyframe list/editor/marks are generic, with `K` opening the selected keyed
  effect and the existing crop-key keys (`a`, `m`, arrows, `e`, `x`, form)
  working for any effect. Proof: `cargo test -p nile --bin nile` effects/TUI
  tests and the action `SPECS`/`sample_actions` parity tests.
- [ ] `subject-in-frame` and `work-in-frame` resolve the time-varying stack at
  each sampled frame (or report unverifiable where the chain cannot be mapped),
  never sampling a composite; `nile audit` and crop checks follow the resolved
  geometry. Proof: check-unit tests for a keyed crop + colour effect and an
  explicitly unverifiable chain.
- [ ] `docs/pitfalls/crop-keyframes.md` (and the AGENTS read-first table) is
  updated for the generalized keyed-effect stack, and the clip-expert reframe
  follow-up is filed/linked if it is not part of this ticket.

## Plan

### Model (first slice)

Generalize the keyframe representation instead of keeping `CropKey` special.
Keep per-effect parameters typed and let each effect own a `Vec<Keyframe<...>>`
(working shape: a generic `Keyframe<P> { at: Seconds, ease: Ease, params: P }`
plus a per-effect `origin: Seconds`; `CropKey` becomes the `P = CropWindow`
case or a serde-compatible alias). Static fields remain the base snapshot when
`keys` is empty. Every effect's `at(local_time)` evaluates the surrounding
keys with the existing exact-rational linear path or smoothstep; numeric
parameters interpolate (including crop `w`/`h` on the frame lattice as the
keyed-crop densifier already does), `Lut.path` is discrete (hold the latest
key's path for this slice; crossfade later). Validation is per kind for every
key plus strictly increasing non-negative `at` and origin bounds. Rust concept
to teach: a generic value snapshot plus a closed `Effect` enum keeps every
per-kind validation/interpolation/rendering branch exhaustive, so adding or
changing a kind cannot compile without handling its keys. Keep one effect per
kind: `add_effect_on` still replaces a same-kind row (no duplicate-kind stack).

Schema: bump `PROJECT_VERSION` and `HISTORY_VERSION`; extend `nile project
migrate` for the prior version (convert v28 `Crop.keys` to generic keyframes;
other effects are static with empty keys); add the v28 fixture migration test.
The runtime model is "no silent compatibility"; old files are refused/migrated
explicitly as today.

### Renderer (second slice)

Replace `keyed_crop_video` with a general stack compiler that resolves the
effect chain per frame and splits into passes only where a non-expressible
parameter changes (geometry sizes / discrete `lut` path), using the existing
keyed-crop pass/densify/concat/PTS-renumber machinery. Continuous parameters
should use ffmpeg expressions where the filter supports them (`crop` x/y,
`eq` with `eval=frame`) and per-frame passes where it does not (`scale`,
size changes); deliverable passes keep the 2× source supersample, previews 1×.
`RENDER_VERSION` bumps so old proxy/still cache entries are abandoned. The
classic static path (`Effect::chain` with no keys) stays byte-identical.
Multi-track overlay compilation uses the same resolved chain. Transitions
beside an animated effect stay refused for this slice (rename/generalize the
refusal in docs); blending keyed effects is a follow-up.

Crop semantics: crop is a normal canvas-space window in both static and keyed
form (x/y/w/h percentages of the picture at that point in the chain; the
sequence fit maps the canvas at the end). This removes the old keyed-crop
output-picture shortcut; the clip expert's portrait/landscape plans must be
reworked against the new chain (follow-up ticket, called out in Outcome/PLAN).

### Actions, CLI, TUI (third slice)

Generalize `Action::CropKey` to an effect-key action that addresses the effect
kind/index and carries the effect's parameter snapshot and ease; update the
`action_table!` row, `SPECS`/`Cmd` parity entries, and the `effect` CLI/`:cmd`
grammar so any kind takes `--at`/`--ease` and edits keys. The TUI crop-key
mode becomes an effect-key mode (rename types/marks; the existing movement,
add, form, ease, delete and diamond-marker behavior applies to any effect;
`K` opens the selected keyed effect). `nile show` and the effects panel show
keys/parameters for every effect.

### Checks and docs (fourth slice)

`Effect::geometry`/`Effect::masks` take the resolved stack at time (or a pure
resolved-effect slice); `subject-in-frame`/`work-in-frame` and the audit check
the time-varying box/window, else mark the chain unverifiable. Update
`docs/pitfalls/crop-keyframes.md` (possibly rename/split to an effects/keyframe
note), the AGENTS read-first row, help text and the keyed-crop/vertical-reframe
docs for the new semantics.

### Risks / decisions to confirm while implementing

- Crop unification removes the current keyed-crop reframe behavior. The clip
  expert planner and existing Kumquat-style plans need a follow-up adaptation;
  call this out before merging the renderer slice.
- Keyed `scale`/geometry size changes can densify to per-frame passes; cap or
  warn on pathological key counts and verify graph size/render time.
- `lut` keying is discrete in this slice; crossfade between LUTs is a later
  decision. `eq` expression support must be verified against the bundled
  ffmpeg/ffprobe floor.
- Project/history version bump is a serialized-shape change; per
  `docs/worktrees.md`, land it on `main` before parallel siblings touch the
  version history.

## Outcome

(filled when the work lands)

## Outcome

Delivered on `feat/keyed-effect-stack` in five commits on top of the claim
(`1195f8aa`): `accebc5d` model/v29, `64a7f95a` general stack renderer,
`59ce95cc` actions/CLI/TUI, `9a58c51b` checks/docs, plus the ticket close.

- **Model**: every `Effect` kind carries `keys: Vec<Keyframe<...>>` + `origin`
  with one flat serde shape (`at`, `ease`, flattened per-kind params; aliases
  `CropKey`/`ScaleKey`/`OffsetKey`/`EqKey`/`LutKey` and param structs
  `CropWindow`/`ScaleParams`/`OffsetParams`/`EqParams`/`LutParams`);
  `ResolvedEffect`, `Effect::at(local)` and `Effect::resolved_stack(effects,
  local)` resolve statically/linearly/smoothstep with origin and discrete
  LUT paths; validation is per kind for every key plus time/origin bounds.
  Split/trim/head-extend/retime/scale/paste move every keyed effect's origin
  or keys while static effects stay static (`keyed_effect`, `effect_stack`
  tests). Project v29 / history v32; `nile project migrate` converts v28 →
  v29 (flat keys carry over, static effects gain no keys) and resets pre-v32
  history; v27 still refuses with a rebuild hint.
- **Renderer**: `graph/stack.rs` is one keyed-stack compiler beside the
  unchanged byte-identical static chain. Any keyed clip compiles as
  frame-aligned per-frame passes (deliverables 2× supersampled, previews 1×)
  resolving the full stack per frame, applying the resolved static chain and
  sequence fit, concatenating and renumbering PTS; crop is canvas-space in
  list order, keyed effects from different kinds stack (one per kind), and
  `RENDER_VERSION` bumps 14→15. `KeyedCropExclusive` is gone; transitions
  beside animated effects still refuse (generalized `KeyedEffectTransition`
  compile error; `KeyedCropTransition` edit error keeps its variant name with
  a generalized message). Hostile key spans/origins still refuse typed via
  `Effect::key_times_representable` (`CropSpan`). `behaviour_effects.rs`
  renders keyed crop + keyed eq/scale and asserts 180 frames, size, contiguous
  PTS and canvas-space pixels; export-crop/fit fixtures were updated for the
  stated semantic change.
- **Actions/CLI/TUI**: `Action::EffectKey { track, clip, at, params:
  EffectKeyParams, ease }` (slot 27) replaces `CropKey`; `:effect`/`nile
  effect` accept `--at`/`--ease` with each kind's parameters for every kind;
  the TUI has a generic effect-key list/editor/form and timeline diamonds for
  crop/scale/offset/eq/lut, `K` opening the selected effect; parity/wire/help
  snapshots refreshed and cross-kind tests added.
- **Checks/docs**: `subject-in-frame`/`work-in-frame` resolve each sampled
  frame's stack (`expect/geometry.rs`) and project through the export tracker;
  keyed crop + colour is verifiable, keyed scale/offset geometry is typed
  `Unverifiable` (naming the kind), blends stay unverifiable; tests added.
  `docs/pitfalls/crop-keyframes.md` (plus annotations/analysis/render-report/
  sequences/mpv-ffmpeg/cli/clipgen/experts/clip docs, README, PLAN, AGENTS
  read-first/CV bullets at 249 lines) updated; follow-up filed as
  `tickets/T-20261215-clip-expert-reframe.md`.

Deviations/notes: the generic key-frame action is named `Action::EffectKey`
with a tagged `EffectKeyParams` enum; the renderer uses frame-aligned passes
for all keyed clips (no separate crop-x/y/eq expression fast path yet —
deferred, functional acceptance met); `KeyedCropTransition`'s variant name was
kept for the edit error while its message/docs are generalized; static-over-
keyed same-kind replacement still refuses with `CropKeysWouldBeLost`.
Residual risk: the old keyed-crop reframe semantics are removed, so the clip
expert portrait/landscape planner and existing plans need the filed follow-up
before being output-compatible; keyed geometry with per-frame passes can grow
the graph on long clips (cap/warn left as a follow-up). Quick gate passed
(3,875 tests, 0 failed, clippy/rustdoc/budgets/parity/docs/version clean).
