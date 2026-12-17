kind: ticket
status: active
area: sequences
branch: fix/trim-sync-span
parent:
blocked-by:

# Ripple trims sync the span they removed, not the suffix boundary

## Context

`action/run/sync.rs::sync_ops` derives a shrink span from `track_shift`'s
old/new suffix boundary (`[new_end, old_end)`) unless a caller passes
`shrink_span`. `Delete` passes `delete_span`; `TrimIn`/`TrimOut` call
`apply_synced(..., None)`, so a trim inherits the suffix span. That is right
for a tail trim (`O`) and wrong for a head trim (`I`): trimming 1 s from the
head of a base V1 clip removes `[new_end, old_end)` (the clip's last second)
from every synced track, so an aligned clip on A2 loses its tail and keeps
source `0..3` while V1 now shows `1..4` — timeline lengths follow, media does
not. Observed on sequence 11 of `261211_Star_Magnolia`: `I` on V1 trimmed the
end of A2. `action/tests/run/sync.rs::a_ripple_trim_shifts_every_track` pins
the suffix behaviour today ("the middle second is removed").

## Acceptance

- [ ] A base-track head trim (`TrimIn` ripple) passes the trimmed head's
      timeline span to the sync planner: with V1 and A2 both holding an aligned
      `src 0..4` clip, `I` at 1 s leaves V1 showing `src 1..4` and A2 showing
      `src 1..4`, both occupying `[0,3)`, with followers aligned; `O` at 3 s
      leaves both showing `src 0..3`.
- [ ] Gap-region and blend trims pass the span their batch actually removed;
      a trim that changes no length (non-ripple `i`/`o`, no-op) plans no sync
      ops.
- [ ] Unit tests in `crates/nle-core/src/action/tests/run/sync.rs` cover
      head/tail clip trims, gap-region trims and a blend edge, replacing
      `a_ripple_trim_shifts_every_track`; `crates/nle-cli/tests/behaviour_sync.rs`
      (or a sibling battery) proves V1/A2 source stays equal after `I` and `O`
      and one undo restores both tracks.
- [ ] `docs/pitfalls/sequences.md` states that a synced track loses the span
      the base edit removed, not the suffix boundary; full gate green.

## Plan

- Resolve the removed span where the trim is planned (decide step) rather than
  inferring it after the batch: snapshot the addressed segment/region/blend
  bounds and snapped edge before applying, yielding a
  `TrimPlan { track, batch, removed: Option<RemovedSpan> }` where
  `RemovedSpan { start: Seconds, end: Seconds }` names the `[start, end)` order.
  Clip/text in-edge removes `[segment_start, edge)`, out-edge
  `[edge, segment_end)`; gap-region trims use the region's resolved bounds; a
  blend trim uses the span moved between its old and new edges, shared with
  `edit/trim/blend.rs` helpers.
- Thread the span through `run_action`'s `TrimIn`/`TrimOut` arms into the
  existing `apply_synced_with_span` (growth stays the planner's job; shrink
  uses the explicit span). Keep the span optional only for callers where
  suffix inference is the defined rule; trim arms always supply one when the
  edit shrinks.
- Teach: the user's intent (the span cut) is passed as a value instead of
  being reconstructed from a rendered diff; `Option<RemovedSpan>` keeps "no
  shrink" explicit and mirrors `delete_span`.
  `T-20261213-track-shift-plan` may supersede the inference later; its
  structural plan must carry the same span and keep these tests green.
  `T-20261217-ripple-sequence-markers` consumes the same removed span for
  sequence point markers.
- Add/adjust the unit and behaviour tests above, run the sync-focused core
  tests and the CLI behaviour battery, then `scripts/check.sh` before the
  final commit.

## Outcome
