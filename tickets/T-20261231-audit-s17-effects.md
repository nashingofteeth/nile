kind: ticket
status: active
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
- [ ] F17.1: `crop_stable` refuses an unrepresentable authored key span cleanly
      instead of panicking, with core guard
      `crop_stable_handles_an_unrepresentable_key_span` in
      `crates/nle-core/src/expect/tests/crop.rs`.
- [ ] F17.2: verify the S15 `checked_frame_range`/`frame_range` fixes cover the
      old `:71/:202/:205` overflow sites; fix any remaining gap or record the
      verification in Outcome.
- [ ] F17.3: `work_in_frame` and `subject_in_frame` compose active adjustment
      layer geometry on the output canvas (crop/scale/offset/matte, fit and
      canvas), with core guard
      `work_in_frame_accounts_for_adjustment_geometry` in
      `crates/nle-core/src/expect/tests/crop.rs`.
- [ ] F17.4: keyed clip and adjustment stacks refuse an unbounded frame-pass
      count with a documented cap and typed `CompileError` before allocating or
      looping, with test
      `keyed_stack_refuses_an_unbounded_frame_pass_count` in
      `crates/nle-ffmpeg/src/graph/tests/effects.rs`.
- [ ] F17.5: `docs/pitfalls/crop-keyframes.md` states the actual check paths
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
Pending.
