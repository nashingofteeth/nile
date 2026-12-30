kind: ticket
status: active
area: sequences
branch: fix/audit-load-invariants
parent:
blocked-by:

# Refuse invariant-violating projects on load/save

## Context
The 2026-12-30 audit found `Project::load`/`save` ran structural validation
and media bounds but not `Project::invariants` (S02 F02.1, F02.2, S17 F02.1,
S13 F06): adjacent gaps, a stored playhead past `last_frame`, and duplicate
effect kinds could enter the model and only fail later in debug asserts or
edits. `crop_stable` also silently inspected only the first `Crop` effect.

## Acceptance
- [ ] `Project::load` and `Project::save` refuse adjacent gaps, a positive
      playhead past `last_frame`, transition invariant violations, and
      duplicate effect kinds for clips, adjustment layers and transition sides.
- [ ] `Document::save` surfaces the same typed `ProjectError` instead of only
      a debug assertion for invariant violations after clamping.
- [ ] `crop_stable` fails a clip with duplicate crop effects rather than
      auditing only the first.
- [ ] Store/core/CLI hostile guards cover invariant load refusal, duplicate
      effects and a positive out-of-range playhead; docs/standards/PLAN/ticket
      current; full gate passes.

## Plan
- Add `ProjectError::Invariant(#[from] InvariantError)` and run
  `Project::invariants()` after `validate` + `check_source_bounds` in the
  store load/save paths; keep existing error variants for earlier checks.
- Reject duplicate effect kinds in `Track::validate` via a shared helper used
  by clip, adjustment and transition-side effect lists.
- Add a duplicate-crop guard to `expect/crop_stable.rs` and regression tests.
