kind: ticket
status: done
area: transitions
branch: fix/audit-transitions-fade
parent:
blocked-by:

# Audit fixes: transition/full-fade trim and delete correctness

## Context

Audit pin `d74939b9` S05 findings:

- F05.1: `trim_or_absorb_head`/`trim_or_absorb_tail` shrink a straddled `Segment::Transition` with `move_blend_edge` after the caller removed a wholly-covered clip owning the moved side, leaving a dangling/non-contiguous blend side that panics in `History::apply`'s invariant assert.
- F05.2: `trim_beside_blend_on` accepts an adjacent transition without checking `transition_only_span`/ownership, so a live clip next to a full-fade span owned by another consumed clip mutates the owned fade (and `extend_edge_on` has the same unchecked adjacency).
- F05.3: `delete_range_through_transitions` folds gaps but never calls `merge_pair` on the new clip seam, leaving two adjacent clips when deleting a gap beside a transition where the generic range path merges.
- F05.4: `delete_segment_leaving_gap` only restores live clip neighbours; deleting a live clip beside a transition-only span owned by another consumed clip discards the owned clip into the gap instead of restoring the consumed clip like deleting the span itself.
- F05.5: transition registry statements are truncated/mis-recorded (`PITFALLS.transitions.007` is `"Speed."`, `.003` truncated), losing the speed-retime and trim-beside-blend rules; `scripts/standards.sh` accepts them.

## Acceptance

- [x] Trimming/extending across a blend never removes a clip that owns a straddled side without repairing the side; hostile layouts leave invariants valid or refuse cleanly with a typed error, no debug panic.
- [x] Live clips adjacent to a transition-only span whose consumed clip still exists never mutate that owned span through trim_beside_blend/extend_edge; both directions tested.
- [x] Deleting a gap beside a transition coalesces restored clip halves like the generic range delete path.
- [x] Deleting a live clip beside an owned transition-only span restores the consumed clip instead of discarding it into a gap, matching deleting the span itself.
- [x] `docs/standards.toml` transition rules `.003`/`.007` state the actual rules (speed-retimed sides, trim-beside-blend ownership) and their guards are mapped.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Trace the straddled-blend trim/absorb callers (`extend.rs`, `absorb.rs`, `blend.rs`, `edge.rs`) and decide whether a blend side with an owner must be restored/repointed or the trim refused before deletion.
- Make adjacency helpers distinguish a free edge blend from a full-fade span owned by another consumed clip, and reuse the check in both trim and extend paths.
- Route range-through-transition gap deletion through the same seam `merge_pair` as generic range deletes.
- Restore the consumed clip when deleting its adjacent live neighbour via the same path as deleting the span itself.
- Fix transition registry entries and add/point guards; teach ownership as part of the segment topology boundary (no side points at an absent clip).

## Outcome

Completed on `fix/audit-transitions-fade`, commits `ee6014ce..14954bca`:
- straddled transition sides reconcile against the absorbing clip/gap (black
  against a gap, typed `BlendNoHandle` on a mismatch), and owned full-fade
  spans refuse trim/absorb upfront with `TransitionOnlySpan`;
- live clips beside owned spans leave them untouched through trim, extend,
  speed changes and effect sync (ownership-aware adjacency);
- range delete restores owned boundary clips and merges restored clip/gap
  seams; deleting a live neighbour restores the consumed clip for dd/ripple in
  both orientations;
- `.003`/`.007` registry statements restored/corrected with guard mappings and
  the transitions pitfall note updated.

Full gate at `14954bca`: 4519 passed (3614 default + 905 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean after
findings F01.1/F04.1/F02.1/F03.1 were fixed.

Deferred: `side_matches_clip` still filters keyed effects for straddled absorb
paths; pre-existing concern outside S05.
