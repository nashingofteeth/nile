kind: ticket
status: active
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
