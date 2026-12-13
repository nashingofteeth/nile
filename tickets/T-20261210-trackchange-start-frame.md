kind: todo
status: active
area: protocol
branch: refactor/history-v30
parent:
blocked-by:

# Remove or use `TrackChange.start_frame`

## Context
`PLAN.md` lists the field as serialized but unused. A later protocol/state
cleanup either consumes it or removes it with a format bump.

## Acceptance
- [x] Consumed with a test, or removed behind the next project/history bump;
  `PLAN.md` drops the bullet.

## Outcome

One commit over `2026135a`: removed the unused `TrackChange.start_frame`
(always zero) and bumped `HISTORY_VERSION` 29 → 30, so old sidecars are
refused rather than silently carrying a dead field. The `v29` refusal is pinned
by `edit::tests::history::sidecar::a_v29_sidecar_is_refused_after_the_v30_bump`;
the legacy-location read test seeds v30. `PLAN.md`, `docs/pitfalls/sequences.md`
and the `docs/clipgen-port.md` handoff row now say v30, and the PLAN bullet is
gone.

Compatibility is the documented policy: a v29 history sidecar is rejected
with a clear error (the project itself is untouched); deleting
`.nile/<project>/history.json` re-baselines undo, which is disposable state.

Verified: `version-check.sh`, the history tests, both clippy gates, and the
quick gate (**3,575 passed**, 2,904 default / 671 headless).
