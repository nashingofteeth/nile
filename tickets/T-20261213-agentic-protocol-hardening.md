kind: ticket
status: active
area: protocol
branch: feat/agentic-protocol-hardening
parent:
blocked-by:

# Harden the wire protocol for agentic clients

## Context

The agentic probe in the timeline sweep
(`/tmp/opencode/timeline-probe-agentic/findings.md`, main `3d9c2dfb`)
emulated goal-directed and erratic automation. Two critical findings landed
with the alignment work: the zero-speed paste panic and the clamp-dropped
phantom history entry. The cross-call and multi-client hazards remain:

- A CLI `undo`/`seek`/`add` beside `serve` is invisible; the server serves
  stale state and its next apply overwrites the CLI edit with a success
  reply.
- Two `--stdio` servers on one project both succeed with independent
  revisions; the reported revision cannot identify the loser.
- The yank register and the edit anchor an apply actually used are shared and
  unreadable (the playhead value is serialized, but its ownership is not), so
  a cross-call paste can insert another client's clip.
- `action.apply` returns `changed`/`playhead`/`desc` but no diff, created ids,
  structured warnings or the anchor used.
- A poisoned (read-only) server still answers reads, and neither `hello` nor
  `project.show` exposes the state.
- `-32602` carries no machine error kind, so an agent has to parse prose.

`docs/pitfalls/protocol.md` is the contract; the call list and `METHODS` live
in `crates/nle-protocol/src/call/mod.rs`, while `catalog.rs` holds the
`wire_catalog!` macro.

## Acceptance

- [ ] A second writer is refused or a stale write is rejected: `--stdio`
      acquires `serve.lock` (`session/lock.rs`) by default, with an explicit
      opt-out for pipes and tests, and a CLI write while served is detected
      instead of overwritten. A two-client test proves exactly one winner and
      no silent loss.
- [ ] `action.apply` returns the preview `diff`, created clip/transition ids,
      structured warnings and the playhead/anchor actually used; `paste`
      honours or explicitly refuses `segment.id`.
- [ ] Cross-call state is owned or visible: the register and pending edit
      anchor are per-client, or `hello` exposes the owner and a stale owner
      refuses. `project.show` stays the persisted `Project`; runtime fields
      go in `hello` or a wrapped reply, not the model.
- [ ] A poisoned server reports read-only in `hello` before a write;
      `-32602` errors carry a machine `kind` in `data` (the range index naming
      landed with the alignment stage 1).
- [ ] `crates/nle-cli/tests/serve_protocol.rs` and a `hostile_*` battery cover:
      CLI-vs-serve stale apply, two stdio servers, a shared register, the
      structured apply result, poison visibility and the error kind.
- [ ] `docs/pitfalls/protocol.md`, `docs/cli.md` and the wire catalog samples
      are updated; `PROTOCOL_VERSION` bumps only for a breaking shape.

## Plan

- Three reviewable commits: isolation and staleness; result and error shapes;
  ownership and poison visibility.
- Reuse `serve.lock` and the intent CAS shape. Prefer an additive `kind` in
  `error.data` over new JSON-RPC codes, and additive reply fields over a
  version bump; add each to `all_calls()` and the `METHODS` assertion.
- Keep the register and anchor per connection where the protocol allows it;
  where a project-wide value has to stay, report its owner in `hello` and
  refuse a cross-owner use. `project.show` returns the persisted `Project`
  (`serve/mod.rs`), so do not smuggle runtime state into it.
- Teach: shared mutable session state is the hazard; a per-client capability
  value makes an illegal cross-client paste unrepresentable rather than
  merely undocumented.

## Outcome
