kind: ticket
status: done
area: playhead
branch: fix/audit-gap-trims
parent:
blocked-by:

# Audit fixes: gap trim, ripple and named-target correctness

## Context

Audit pin `d74939b9` S03 findings:

- F01.k: `trim_in_ripple_at_on`/`trim_out_ripple_at_on` on a gap take the `trim_*_at_on` neighbour-growth path instead of rippling the gap; a leading gap can fail `BeforeAsset` and a middle gap extends the neighbour while preserving length, disagreeing with `trim_at_on(..., ripple=true)`.
- F02.k: the ripple retain filter strips gap ops by shape, but `coalesce_gaps_in_batch` can return a whole-track `replace_track_batch`; stripping its gap inserts corrupts the batch and fails `SegmentNotFound(1)`.
- F03.k: `shrink_gap_region` partially shrinks one fragment of an adjacent-gap region without coalescing, leaving adjacent `Gap` segments and violating invariants.
- F04.k: a named trim (`--seg`) on a subsequent fragment of an adjacent-gap region routes through the region clamp instead of `TrimWouldConsume`, deleting/merging the named fragment and shifting indices; a partial named trim also leaves adjacent gaps.
- F05.k: ripple growth in `extend_gap_tail_on`/`extend_gap_head_on` bypasses `coalesce_gaps_in_batch`, so `insert_gap_on` at an adjacent-gap seam leaves two adjacent gaps and violates invariants.
- F06.k: stale comment in `tui/tests/extend_sides.rs`.

## Acceptance

- [x] `trim_in_ripple`/`trim_out_ripple` on a leading or middle gap match `trim_at_on(..., ripple=true)`: shrink the gap and slide followers without growing neighbours or `BeforeAsset`.
- [x] Ripple trims on a clip/text/adjustment beside adjacent-gap regions work without strip-mutating whole-track coalesce batches.
- [x] Partial trims of an adjacent-gap region yield one gap and pass `Project::invariants()`.
- [x] Named trims targeting a fragment of an adjacent-gap region refuse with `TrimWouldConsume` and leave the track unchanged.
- [x] Ripple gap growth/insert at an adjacent-gap seam coalesces to one gap and passes invariants.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Route ripple gap trims through the region shrink helper from `trim_*_at_on` instead of adding leftover-gap ops then filtering them; pass a ripple flag so clip/text/adjustment trims skip gap ops entirely.
- Canonicalize `shrink_gap_region` to one surviving gap (Replace first + Remove rest) so partial region trims can never leave adjacent gaps.
- Reject named trims on multi-fragment gap regions before routing as `TrimWouldConsume`; keep the own-edge no-op case.
- Wrap ripple gap growth branches in `coalesce_gaps_in_batch`.
- Fix the stale TUI comment and add the audit-named guard tests.

## Outcome

Completed on `fix/audit-gap-trims`, commits `518e45e6..af0181c2`:
- ripple gap trims shrink the gap region and slide followers, matching
  `trim_at_on(..., ripple=true)`; the fragile retain filter was replaced by a
  `ripple` flag on the edge trim helpers;
- `shrink_gap_region` canonicalizes an adjacent-gap region to one surviving
  gap with checked arithmetic;
- named trims on multi-fragment gap regions refuse `TrimWouldConsume` after
  the own-edge no-op;
- ripple gap growth, `insert_gap_on` over a gap fragment, `insert_gap_on`
  past the end, and trailing `extend_gap_end_on` all coalesce adjacent gaps;
- stale TUI and helper doc comments corrected.

Full gate at `af0181c2`: 4526 passed (3621 default + 905 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean after
findings F01.k–F06.k, F01.1 (`insert_gap_on`/`extend_gap_end_on` coalesce),
F01.2 (insert past end coalesce) and doc-comment drift were fixed.

Deferred: paste's direct gap-over-gap branch and `extend_gap_end_on` shrinking
a hostile trailing adjacent-gap region from inside an earlier fragment remain
outside S03; worth normalizing if hostile-input handling beyond the audit
paths is wanted.
