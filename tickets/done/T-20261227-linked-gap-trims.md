kind: ticket
status: done
area: sequences
branch: fix/linked-gap-trims
parent:
blocked-by:

# Linked gap-layout trims

## Context
`trim_plan` handles a non-ripple trim on a gap that extends a linked clip by
replaying positional `trim_out_on`/`trim_in_on` at the addressed playhead on
every member track. When linked members hold different gap layouts that can
land in an unrelated clip or gap, trim the wrong edge, or fail halfway; a
linked group also has no guard against mismatched/absent gaps.

## Acceptance
- [x] Gap-edge trims resolve the addressed gap edge once from the snapped
      playhead and clamp, then preflight every linked member by clip id: the
      member clip must sit directly beside a gap region on the addressed side
      and the common snapped edge must be a valid interior edge of that region.
- [x] Compatible differing gap lengths (same common edge inside every member
      gap) apply one snapped edge to every member in one undo entry; a missing
      or mismatched gap layout refuses the whole group with `LinkGroup` before
      any op/history change.
- [x] Core tests cover trim-out and trim-in compatible differing gaps plus
      missing/mismatch refusal; CLI behaviour test proves the linked gap trim
      and refusal; docs/standards/PLAN/ticket current; full gate passes.

## Plan
- New `action/run/linked/gap_trim.rs` (called from `trim_plan` for the
  non-ripple gap branch): compute the addressed gap region edge using the same
  snap/clamp rule as trim routing (`snap_time`, one frame margin), preflight
  each member's adjacent gap region from its clip id and side, then plan
  `edit::trim_out_on`/`trim_in_on` at that one edge for every member. Refuse
  with `LinkGroup(link, "linked clip #N has no matching gap layout at ...")`
  when a member lacks the gap or the edge is outside its interior.
- Rust concept: resolve a typed edge once (decide) from the model's exact
  rationals, then apply pure edit batches per member (apply) without replaying
  positional lookups that could re-target unrelated segments.

## Outcome
- Branch `fix/linked-gap-trims`, commits `e33ff820` (per-member gap preflight
  and common edge trim) and `613ab11d` (nile-review F01.1 exact edge applied
  without f64 re-snap, F02-F04 close/ordering/plan nits) plus this close.
- `linked/gap_trim.rs` resolves the addressed gap edge once with the same
  exact snap and one-frame clamp as trim routing, preflights every linked
  member by clip id (member clip directly beside an adjacent gap region on the
  addressed side and the common edge inside that region's interior), and
  applies the exact `Seconds` edge through `edit::trim_out_at_on`/
  `trim_in_at_on` on each member's gap segment. Compatible differing gap
  lengths trim together in one undo entry; absent/mismatched layouts refuse
  with `LinkGroup` before any op/history change.
- Rust concept: resolve a typed exact-rational edge once (decide), then apply
  pure trim batches per member (apply) instead of replaying positional
  lookups/f64 re-snapping that could re-target or diverge tracks.
- Tests: core `action/tests/run/linked_gap_trim.rs` (4 tests: trim-out/trim-in
  compatible differing gaps, mismatch/absent refusal, off-grid gap bounds
  exact edge) and CLI `behaviour_linked_gap_trims.rs` (2 tests). Docs
  (`sequences`), rule `PITFALLS.sequences.044`, required registry list and
  PLAN updated.
- Review: F01.1-F04.1 addressed in `613ab11d`; follow-up clean.
- Full gate: 4,854 passed, 0 failed, 0 ignored (3,870 default + 984 headless),
  release build and demo pass; docs gate passes after this close.
- Residual risk: gap-edge trims remain non-ripple linked-scope only (ripple
  gap trims shrink the gap without extending clips, as before).
