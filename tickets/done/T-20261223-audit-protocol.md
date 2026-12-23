kind: ticket
status: done
area: protocol
branch: fix/audit-protocol
parent:
blocked-by:

# Audit fixes: JSON-RPC malformed notifications and lock documentation

## Context

Audit pin `d74939b9` S09 protocol/lock findings:

- F09.3: `is_notification` accepts any object with a `method` key and no/null `id`, without checking `jsonrpc == "2.0"` or that `method` is a string; malformed id-less frames are silently swallowed instead of returning `-32600` with `id: null`.
- F09.4: `docs/pitfalls/protocol.md` says a dead lock is cleared by PID/mtime checks; the lock has no mtime check (socket probe + PID liveness via `ps`).
- F09.5: `session/lock.rs` doc comment says a partial/unreadable lock file is `None` and therefore stale, while `acquire_with` treats it as a live/starting owner and refuses.

## Acceptance

- [x] `is_notification` requires JSON-RPC 2.0, a string method, and no/null id; malformed id-less requests return `-32600` with `id: null` and serving continues; unit guard covers invalid version/non-string/missing fields.
- [x] Protocol pitfall describes the lock's actual socket-probe + PID-liveness staleness rule.
- [x] `read_owner` doc comment matches the refusing behavior for unreadable/partial locks.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Tighten `is_notification`; add wire_transport test with malformed id-less requests followed by a valid call, and extend the transport unit guard.
- Correct the protocol pitfall lock sentence and the `read_owner` doc comment.
- Commit, gate, review and close.

## Outcome

Completed on `fix/audit-protocol`, commits `5eac2bb4..01565618`:
- `is_notification` requires JSON-RPC 2.0, a string method, and only an
  absent/null id, so malformed id-less frames reach the invalid-request path
  (`-32600`, `id: null`) and serving continues; unit and wire transport guards
  cover invalid version, non-string/missing method and a following valid call;
- `docs/pitfalls/protocol.md` describes stale-lock clearing as socket-probe
  failure plus PID liveness (`ps -p`), not mtime;
- `read_owner` documents that `acquire_with` refuses partial/unreadable locks
  as starting/foreign owners.

Full gate at `01565618`: 4557 passed (3643 default + 914 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean.

Deferred: none.
