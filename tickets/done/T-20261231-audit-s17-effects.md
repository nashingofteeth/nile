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
  onto the output canvas and `EffectGeometry::adjusted` composes resolved
  active adjustment stacks from the clip's track upward (unmuted video
  tracks, export order, segment-local time) as full-canvas operators
  through the export's picture tracker; `work_in_frame` and
  `subject_in_frame` switch to output-pixel geometry when adjustment
  geometry is active and require the report canvas. Guards:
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
- Review fixes (commit `882df080` plus this docs/ticket commit):
  - F01.1: adjustment geometry now composes as a full-canvas operator
    tracked from `Picture::full(canvas)` (`EffectGeometry::adjusted`), then
    maps/intersects the clip box, map and mask; non-full clip crops plus
    adjustment crop/scale/offset/matte agree with export in work/subject.
    Guards:
    `expect/tests/crop.rs::work_in_frame_tracks_adjustment_geometry_on_the_canvas`
    and
    `expect/tests/subject.rs::subject_in_frame_tracks_adjustment_geometry_on_the_canvas`
    (two uncited work-in-frame tests moved to `work_in_frame_rounding.rs`
    to keep `crop.rs` within its line budget).
  - F01.2: `MAX_DENSE_CROP_PASSES = 10_000` bounds the legacy dense crop
    planner; checked densification returns `None` at the fps ceiling and
    `crop_stable` answers Unverifiable. Guard:
    `expect/tests/crop.rs::crop_stable_refuses_a_dense_plan_at_the_fps_ceiling`.
  - F01.3: `docs/pitfalls/render-report.md` records that work-in-frame
    needs the report canvas for `contain`/`cover` or active adjustment
    geometry (even `stretch`), while subject-in-frame needs it for `cover`
    or active adjustment geometry (`contain` without adjustments works
    without one).
  - F01.4: removed stale pre-review pending-gate wording so the ticket
    records the current post-review quick gate below.
- Quick gate (`scripts/check.sh --quick`): 5,078 passed, 0 failed, 0 ignored
  (post-review; pre-review was 5,075).
- Final S17 drift/nit fixes (this commit): `render-report.md` and
  `PITFALLS.annotations.035` distinguish work-in-frame canvas needs
  (`contain`/`cover` or adjustment geometry) from subject-in-frame (`cover`
  or adjustment geometry only; `contain` without adjustments works without
  canvas, pinned by `subject_in_frame_models_cover_fit`); the quick gate is
  one current post-review 5,078 line; F17.3 names `EffectGeometry::adjusted`;
  and the fit-from-report doc comment sits back on its test in `crop.rs`.
- Review-fix verification observed: `cargo test -p nle-core --lib` 1,134
  passed, 0 failed; `cargo test -p nle-ffmpeg --lib` 157 passed, 0 failed;
  `cargo clippy -p nle-core -p nle-ffmpeg --all-targets -- -D warnings`,
  `RUSTDOCFLAGS="-D warnings" cargo doc -p nle-core -p nle-ffmpeg --no-deps`,
  `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
  `scripts/complexity-budget.sh`, `scripts/doc-budget.sh` (31 docs, 4,682
  lines), `scripts/standards.sh` (434 rules: 408 enforced, 0 enforceable,
  0 code-shape, 26 rationale), `scripts/standards-boundaries.sh`,
  `scripts/tickets.sh check` and `git diff --check` pass.
