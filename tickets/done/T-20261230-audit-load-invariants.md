kind: ticket
status: done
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
- [x] `Project::load` and `Project::save` refuse adjacent gaps, a positive
      playhead past `last_frame`, transition invariant violations, and
      duplicate effect kinds for clips, adjustment layers and transition sides.
- [x] `Document::save` surfaces the same typed `ProjectError` instead of only
      a debug assertion for invariant violations after clamping.
- [x] `crop_stable` fails a clip with duplicate crop effects rather than
      auditing only the first.
- [x] Store/core/CLI hostile guards cover invariant load refusal, duplicate
      effects and a positive out-of-range playhead; docs/standards/PLAN/ticket
      current; branch quick gate passes (the full gate runs on merged main).

## Plan
- Add `ProjectError::Invariant(#[from] InvariantError)` and run
  `Project::invariants()` after `validate` + `check_source_bounds` in the
  store load/save paths; keep existing error variants for earlier checks.
- Reject duplicate effect kinds in `Track::validate` via a shared helper used
  by clip, adjustment and transition-side effect lists.
- Add a duplicate-crop guard to `expect/crop_stable.rs` and regression tests.

## Outcome
- Branch `fix/audit-load-invariants`, commit range `f36650d9..HEAD`:
  `800ad98c` (load/save invariants), `01f68b94` (dip round-trip fixture),
  `d7a03bea` (ticket close), `21674852` (clamp output invariant-safe),
  `5b56fba8` (split clamp helpers), `777c9f28` (align clamped transition
  sides), `1ce920d8` (leave owned full-fade spans alone during clamp),
  `3eb0bf87` (re-review clamp fix and AGENTS approval item),
  `816b7441` (quick gate total), plus the follow-up transition-side mismatch
  store guard and ticket update commits.
- `Project::load` and raw `Project::save` now enforce `Project::invariants`
  through `ProjectError::Invariant`; `Document::save` surfaces the invariant
  error instead of only a debug assertion. `Track::validate` rejects duplicate
  effect kinds on clips, adjustment layers and transition sides, and
  `crop_stable` fails duplicate crop effects.
- Tests: store invariant load/save refusal (adjacent gaps, out-of-range
  playhead, transition-side mismatch, duplicate effect kinds), core
  duplicate-effect validation,
  duplicate-crop expectation refusal, and CLI hostile load-invariants tests;
  the dip round-trip fixture now satisfies transition invariants.
- Docs: sequences/playhead/crop-keyframes pitfalls and registry guards updated;
  PLAN audit note updated.
- Review follow-ups: `clamp_to_media` folds gaps left by a dropped sub-frame
  clip only when a segment dropped, and shifts transition clip sides to stay
  contiguous with grid-snapped neighbouring clips (including across a gap and
  after transition duration snap, or drops the transition when its side no
  longer fits the media), with store save/load guards; stale duplicate-effect
  comment corrected in `tui/tests/fx.rs`. Re-review follow-up: owned full-fade
  spans (owner id + black side) are exempt from clamp side alignment/drop so a
  snapped or dropped neighbour cannot rewrite or delete the consumed clip's
  span and strand its annotation; `check_source_bounds` doc now describes the
  actual clamp paths; core clamp and store save/load guards added.
- Residual risk: full release/demo integration gate runs once on merged main
  for the audit batch.
- Open approval item (F02.1): `AGENTS.md:68` still says `Document::save`
  debug-asserts invariants although it now returns `ProjectError::Invariant`.
  Editing `AGENTS.md` requires approval, so this stays a documented residual
  until approved.
- Quick gate (`scripts/check.sh --quick`): 4,946 passed, 0 failed, 0 ignored.
