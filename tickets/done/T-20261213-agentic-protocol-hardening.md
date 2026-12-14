kind: ticket
status: done
area: protocol
branch: feat/agentic-ownership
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

- [x] A second writer is refused or a stale write is rejected: `--stdio`
      acquires `serve.lock` (`session/lock.rs`) by default, with an explicit
      opt-out for pipes and tests, and a CLI write while served is detected
      instead of overwritten. A two-client test proves exactly one winner and
      no silent loss.
- [x] `action.apply` returns the preview `diff`, created clip/transition ids,
      structured warnings and the playhead/anchor actually used; `paste`
      honours or explicitly refuses `segment.id`.
- [x] Cross-call state is owned or visible: the register and pending edit
      anchor are per-client, or `hello` exposes the owner and a stale owner
      refuses. `project.show` stays the persisted `Project`; runtime fields
      go in `hello` or a wrapped reply, not the model.
- [x] A poisoned server reports read-only in `hello` before a write.
- [x] `-32602` errors carry a machine `kind` in `data` (the range index naming
      landed with the alignment stage 1).
- [x] `crates/nle-cli/tests/serve_foreign.rs` and a `hostile_*` battery cover:
      CLI-vs-serve stale apply (both directions), two stdio servers, a shared
      register, the structured apply result, poison visibility and the error
      kind.
- [x] `docs/pitfalls/protocol.md`, `docs/cli.md` and the wire catalog samples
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

Stage 1 (isolation and staleness) is in this branch; stages 2–3 remain.

- `nile serve --stdio` now acquires `serve.lock` before loading anything;
  `--stdio --no-lock` is the explicit opt-out for pipes and harnesses. The
  refusal names the live server (`Owner::Serve`), and the clap flag joins
  `BOOL_FLAGS` (`no-lock`).
- `Session` records the project and history stamps beside the register stamp.
  `changed_on_disk`/`reload` adopt a foreign writer's project, sidecars and
  register; the actor survives so reloaded edits still say `nile-serve`.
- `ServeHandler::handle` tries to adopt a foreign write before every call;
  `ensure_writable` requires the reload for a mutation. A one-shot CLI edit
  is therefore visible on the next call, and the stale `base_revision` fails
  CAS instead of overwriting it. A read keeps its snapshot when the new
  files cannot be read; a mutation returns an internal error. A missing
  project is not a foreign snapshot (the save either recreates it or fails
  and poisons).
- One-shot CLI saves are bounded by the same stamps: `save_project`/
  `save_history` refuse (`SessionError::Stale`) when another writer saved
  after they loaded, and `WriteGuard` does the same for the raw
  `Document` paths (`add`, `detect --append`, sequence/group commands). A
  stale CLI can no longer overwrite an acknowledged server edit; a missing
  project is still not treated as foreign.
- Tests: `session::tests::reload_adopts_a_foreign_project_and_history_write`,
  `a_stale_session_does_not_overwrite_a_saved_edit`,
  `a_sidecar_only_write_is_foreign`, `a_write_guard_refuses_a_later_save`,
  `reload_preserves_the_server_actor`; `serve_foreign` gains
  `stdio_server_takes_the_session_lock`, `stdio_no_lock_allows_a_second_server`
  and `a_foreign_cli_write_is_adopted_not_overwritten` (stale CAS, CLI track
  survives, retry at the fresh revision, undo removes only the server edit).
Stage 2 (apply result and error kinds) is also in this branch.

- `Outcome` carries `diff`, `warnings`, `created` (active-sequence clip and
  transition ids, timeline order) and `anchor` (the exact `from`, else the
  stored playhead); `action.apply` fills all four. `Preview` now flattens the
  same `Outcome`, so preview and apply decode through one client type and the
  wire shape stays flat.
- An explicit `Paste.segment` clip must send `"id": 0`; a hard-coded id is a
  wire refusal (`-32602`, `kind: paste_explicit_id`) at the server boundary,
  so internal CLI/TUI/fixture pastes keep their ids and agents read `created`
  instead of guessing.
- Every `-32602` carries `data.kind`; `edit_rpc` names the common model
  refusals (`clip_not_found`, `segment_not_found`, `blend_no_handle`,
  `paste_explicit_id`, `empty_batch`, `speed_blend`, `too_long`, …) and
  `invalid_params` is the decode default. The reply fields are additive; v6
  is the explicit-paste-id validation tightening.
- Tests: `serve_apply_shape` (diff/created/anchor, timeline order, preview,
  no-op, kinds, paste id, intent apply). The refusal is wire-level, so no
  model unit test is needed.
Review S09 fixes: `created` keeps timeline order instead of sorting ids;
`intent.apply` runs the same explicit-paste guard and fills
`diff`/`warnings`/`created`/`anchor`; protocol **v6** records the nonzero
paste-id refusal (the reply fields stay additive); the error-kind table covers
batch/effect/speed/asset/range refusals; the clip expert's wire pastes now
send the `0` sentinel (its predicted cursor still anchors expectations).
Tests add timeline order, preview-anchor-no-created, no-op, transition,
intent refusal and intent shape.
Stage 3 (ownership and poison visibility) is in this branch.

- `Hello` gains `client`, `register_owner`, `anchor_owner` and `read_only`.
  The socket `ConnectionHandler` stamps its bus id before each call; stdio uses
  its single bus id. `yank`/`yank_range` set the register owner; `playhead.set`
  sets the anchor owner. `project.show` stays the persisted model.
- A register paste (`segment: null`) from a different client is `-32602`
  with `kind: register_owned`; the owner and an unowned register may paste.
- A poisoned handler reports `read_only` in `hello` before any write; reads
  keep working and `project.show` has no runtime field.
- Tests: `serve::tests::ownership` (owner stamp, stale refusal, anchor owner,
  poison hello) and `serve_ownership` (two socket clients).
Review S10 fixes: `intent.apply` shares the register guard/stamp; any apply,
intent apply or sequence switch that moves the shared cursor stamps
`anchor_owner`; a one-shot CLI register write is adopted and clears the owner;
a `[Yank, Paste]` batch is allowed; the save-failure test asserts `hello`
reports the real poison reason. `SessionOwnership` names the shared state
honestly.
- Docs: `docs/pitfalls/protocol.md` hello/ownership/error-kind section.
- Docs: `docs/pitfalls/protocol.md` (lock + foreign-writer adoption),
  `docs/cli.md` (`--no-lock` and the reload contract), `docs/experts.md`
  (`spawn_stdio` takes the lock).

### Final closeout

Three stages landed. Stage 1 (merged `6d36b522`, plus the macOS lock fix
`27b482b7`) locked `--stdio`, refused a stale writer and adopted a foreign CLI
edit. Stage 2 (merged `eb861bb6`) added the apply report (`diff`, `warnings`,
timeline-ordered `created`, exact `anchor`), the `0` paste-id sentinel and
`data.kind` on every `-32602`; protocol v6 names the id tightening. Stage 3
(this branch) exposes `client`/`register_owner`/`anchor_owner`/`read_only` in
`hello`, refuses another client's register paste (`register_owned`), and
stamps every cursor move. The final integration gate reported **3640 passed**
(2940 default + 700 headless), plus release/install/demo.

Residual decisions: a server restart has no persisted register owner (the
persisted register is ownerless and accepts anyone), `intent.preview` is a
guarded read that may still show another client's register, `nile mcp` has no
connection id behind its read-only handler, and the AGENTS `--stdio --no-lock`
exception still needs approval.
