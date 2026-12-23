kind: ticket
status: done
area: sequences
branch: fix/audit-speed
parent:
blocked-by:

# Audit fixes: checked source spans, tiny time formatting and adopted fps

## Context

Audit pin `d74939b9` S06 speed/time and S15 panic findings:

- S06 F01.1: unchecked `source_span` (which calls `source_time(...).expect`) in trim gap/edge and extend paths lets a validated project with an accepted extreme speed panic on `Ratio` overflow instead of returning typed `TooLong`; the same pattern is in surrounding raw source-bound `+`/`-` and the straddled-neighbour split in absorb.
- S06 F03.1: `format_seconds` rounds to six decimals and maps every positive value below `5e-7` to `0`, so a tiny positive source span/rate prints as `0` and feeds `0` into ffmpeg `trim`/`setpts` instead of keeping a nonzero plain decimal.
- S15 F01.1: `Document::set_sequence` and `Project::adopt_inserted_format` copy an asset-probed `fps` straight into the project without `check_sequence_fps`, so `parse_rate("0/1")` or an over-ceiling rate bypasses the frame-rate guard until save.

## Acceptance

- [x] All trim/extend source-bound arithmetic goes through checked rational helpers (including the blend/absorb split path) and refuses with `TooLong`; a validated hostile-speed project no longer panics in trim/extend/absorb.
- [x] `format_seconds` keeps nonzero positive rationals nonzero in plain decimal form (exact terminating small values; up to 12 significant digits otherwise) and the graph compiler emits nonzero `trim`/`setpts` values for a sub-microsecond span, guarded by unit and graph tests.
- [x] `Document::set_sequence` returns a typed `ProjectError` refusal for zero/over-ceiling fps without mutating; `Project::adopt_inserted_format` validates the probed fps before assignment; adoption and set-sequence guards cover both bad rates.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Add `checked_source_edge` and replace the unchecked source spans/raw source-bound arithmetic in trim/edge and extend; add checked clip split helpers for the absorb path.
- Add a plain-decimal fallback in `format_seconds` only when six-decimal formatting would print zero for a nonzero value, keeping existing outputs/byte-identical graphs otherwise; update the sampling comment and add time/graph guards.
- Validate fps in `set_sequence` (returning `Result`) and `adopt_inserted_format` (returning `Result<bool, ProjectError>`), update callers/tests and add refusal guards.
- Commit in logical slices, gate, review and close.

## Outcome

Completed on `fix/audit-speed`, commits `af80dd9e..2461e819`:
- `source_span` and surrounding raw source/timeline rational arithmetic in
  trim/extend/absorb now route through checked helpers returning typed
  `TooLong`; checked clip-split helpers cover straddled neighbours, guarded by
  hostile-speed gap and coprime-denominator extend tests;
- `format_seconds` keeps tiny positive values plain-decimal and nonzero, exact
  for terminating denominators (including >12-digit values such as `1/2^40`)
  and up to 12 significant digits otherwise; guarded by time and graph tests;
- `Document::set_sequence` (`Result<(), ProjectError>`) and
  `Project::adopt_inserted_format` (`Result<bool, ProjectError>`) validate fps
  via `check_sequence_fps` before assignment, with zero/over-ceiling guards;
- stale `source_span` references updated in `docs/history.md`,
  `docs/clipgen-port.md` and `scripts/review/queue.md`.

Final full gate at `2461e819` (code unchanged since `0b01eb82`, doc-only amend
verified by diff): 4563 passed (3649 default + 914 headless), 0 failed /
0 ignored; complexity budget, rustdoc, docs budget and standards passed; local
`shellcheck` unavailable. Review clean after fix rounds (unchecked deltas,
truncating terminating decimals, stale symbol docs).

Deferred: none (S06 F02.1 extend-preview mapping is tracked in the separate
`fix/audit-extend-preview` slice).
