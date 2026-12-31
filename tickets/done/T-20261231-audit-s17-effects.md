kind: ticket
status: done
area: tooling
branch: fix/audit-s17-effects
parent:
blocked-by:

# Fix S17 keyed-effect, CV geometry and pass-bound findings

## Context
The S17 audit (keyed effects, geometry and CV checks) found five open issues:
`crop_stable` computes `pass.end - pass.start` with unchecked rational
subtraction and panics on a validated crop whose key span is unrepresentable
(F17.1); evaluate/frame_range arithmetic overflow needs verification against the
S15 fixes (F17.2); CV geometry checks ignore active adjustment-layer Crop/Scale/
Offset/Matte stacks on the output canvas (F17.3); keyed clip and adjustment
stacks materialise `round(duration*fps)` frame passes without a bound (F17.4);
and `docs/pitfalls/crop-keyframes.md` claims crop-stable resolves the stack at
each sampled frame even though it reads the legacy authored pass planner
(F17.5).

## Acceptance
- [x] F17.1: `crop_stable` refuses an unrepresentable authored key span cleanly
      instead of panicking, with core guard
      `crop_stable_handles_an_unrepresentable_key_span` in
      `crates/nle-core/src/expect/tests/crop.rs`.
- [x] F17.2: verify the S15 `checked_frame_range`/`frame_range` fixes cover the
      old `:71/:202/:205` overflow sites; fix any remaining gap or record the
      verification in Outcome.
- [x] F17.3: `work_in_frame` and `subject_in_frame` compose active adjustment
      layer geometry on the output canvas (crop/scale/offset/matte, fit and
      canvas), with core guard
      `work_in_frame_accounts_for_adjustment_geometry` in
      `crates/nle-core/src/expect/tests/crop.rs`.
- [x] F17.4: keyed clip and adjustment stacks refuse an unbounded frame-pass
      count with a documented cap and typed `CompileError` before allocating or
      looping, with test
      `keyed_stack_refuses_an_unbounded_frame_pass_count` in
      `crates/nle-ffmpeg/src/graph/tests/effects.rs`.
- [x] F17.5: `docs/pitfalls/crop-keyframes.md` states the actual check paths
      (subject/work-in-frame resolve the stack and adjustments; crop-stable
      reads the legacy pass planner).

## Plan
- Make `crop_stable` use checked span subtraction and checked dense planning so
  hostile rational spans become an unverifiable outcome with a detail naming
  the unrepresentable span.
- Track the clip's output-canvas geometry through fit and the resolved active
  adjustment layers above (and on) its track, applying the export's own
  `Effect::apply` picture tracker in output pixels; feed that geometry into
  both CV checks and thread the report canvas into the adjustment path.
- Use `whole_frames` plus a documented `MAX_KEYED_PASSES` cap in one shared
  keyed-pass counter for clip stacks and keyed adjustment spans, returning a
  new typed `CompileError` variant before any graph string or split allocation.
- Rust concept: checked/fallible boundary arithmetic and an explicit typed
  refusal instead of relying on `Ratio` operators; model composition reuses the
  export's geometry tracker rather than duplicating geometry math.

## Outcome
- Branch `fix/audit-s17-effects`, commits `a0e29cae` (claim),
  `0b11df62` (F17.1 crop-stable checked spans), `5c2186e6` (F17.3
  adjustment geometry composition in CV checks), `401e8baf` (F17.4 keyed
  pass cap), plus this ticket-close commit.
- F17.1: `crop_stable` now uses `checked_sub` for the authored pass span
  and `checked_crop_passes_at` for the dense hold-size plan; an
  unrepresentable key span returns an Unverifiable outcome naming the span
  instead of panicking or silently dropping the plan. Guard:
  `expect/tests/crop.rs::crop_stable_handles_an_unrepresentable_key_span`.
- F17.2 verified on main (no code change): old `evaluate.rs:71` tolerance
  add/sub is `checked_frame_range` with the huge-tolerance test; old
  `:202/:205` `frame_range` `first + 1`/`last.max(first + 1)` use
  `checked_add` returning `Option` with the frame-edge overflow test.
- F17.3: `EffectGeometry::fitted` maps clip geometry through the report fit
  onto the output canvas and `EffectGeometry::applied` applies resolved
  active adjustment stacks from the clip's track upward (unmuted video
  tracks, export order, segment-local time) through the export's
  `Effect::apply` tracker; `work_in_frame` and `subject_in_frame` switch to
  output-pixel geometry when adjustment geometry is active and require the
  report canvas. Guards:
  `expect/tests/crop.rs::work_in_frame_accounts_for_adjustment_geometry`
  (crop/scale/offset/matte, cover, missing canvas) and
  `expect/tests/subject.rs::subject_in_frame_accounts_for_adjustment_geometry`.
- F17.4: `MAX_KEYED_PASSES = 10_000` and shared `keyed_pass_count` (exact
  `whole_frames(duration, fps)`) bound clip keyed stacks and keyed
  adjustment spans before split labels/pass buffers; over-cap or overflow
  returns the typed `CompileError::KeyedPassLimit`. Guard:
  `graph/tests/effects.rs::keyed_stack_refuses_an_unbounded_frame_pass_count`
  covers both paths.
- F17.5: `docs/pitfalls/crop-keyframes.md` now states subject/work-in-frame
  resolve the clip stack plus active adjustment geometry, crop-stable reads
  the legacy authored pass planner, and keyed stacks cap passes; the
  `PITFALLS.crop-keyframes.008` statement and citations follow.
- Verification observed: focused guard tests pass; `cargo test -p nle-core
  --lib` 1,131 passed, 0 failed; `cargo test -p nle-ffmpeg --lib` 157
  passed, 0 failed; `cargo clippy -p nle-core -p nle-ffmpeg --all-targets
  -- -D warnings` pass; `RUSTDOCFLAGS="-D warnings" cargo doc -p nle-core
  -p nle-ffmpeg --no-deps` pass; `cargo fmt --all -- --check`,
  `scripts/line-budget.sh`, `scripts/complexity-budget.sh`,
  `scripts/doc-budget.sh` (31 docs, 4,682 lines), `scripts/standards.sh`
  (434 rules: 408 enforced, 0 enforceable, 0 code-shape, 26 rationale),
  `scripts/standards-boundaries.sh`, `scripts/tickets.sh check` and
  `git diff --check` pass.
- Not done: quick gate (`scripts/check.sh --quick`) was not run per the
  slice instruction; it is pending the primary session after merge.
- Quick gate (`scripts/check.sh --quick`): 5,075 passed, 0 failed, 0 ignored.
