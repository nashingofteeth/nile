kind: ticket
status: done
area: tooling
branch: fix/audit-s09-protocol
parent:
blocked-by:

# Fix S09 protocol transport audit findings

## Context
The S09 audit found four protocol/serve transport gaps: a stdio `nile serve`
writer blocked mid-`write_all` could still wedge shutdown because only a full
writer queue skipped the join (F01.1); client requests used unbounded
`write_all` while `nile` remote and `nile-mcp` set only read timeouts (F01.2);
`nile mcp` and `nile-mcp` read MCP stdio with a blocking `BufReader` and no
partial-frame deadline (F01.3); and `docs/pitfalls/protocol.md` pointed timeout
guards at `nle-protocol` instead of the front-end transports and omitted
`serve_protocol.rs` from the Serve guards (F01.4).

## Acceptance
- [x] F01.1: stdio shutdown never blocks forever on a writer stuck mid-write;
      `stdio_large_reply_with_unread_stdout_exits` passes.
- [x] F01.2: client writes are bounded by a socket write timeout and a timed-out
      write marks the connection failed; `a_stalled_reader_times_out_the_client_write`
      passes.
- [x] F01.3: `nile mcp` and `nile-mcp` enforce the MCP stdio partial-frame
      deadline while preserving normal EOF/malformed input;
      `mcp_partial_frame_cannot_wedge` passes in both front-ends.
- [x] F01.4: protocol pitfall transport/serve guard pointers name the actual
      front-end transports and guards.
- [x] Focused tests, existing serve/socket/MCP/remote tests, fmt, line,
      complexity, doc, standards, tickets and `git diff --check` pass; quick
      gate is left for the primary session.

## Plan
- Give the stdio writer join a bounded drain grace and detach a writer still
  blocked after it; socket cleanup already shuts the socket before joining.
- Set `set_write_timeout` alongside the reader timeout in `client_from_stream`
  and `nile-mcp` main; keep `Client` timeout-free (the transport owner sets it)
  so a timed-out write stays a fatal `ClientError::Io`.
- Wrap MCP stdin in the existing `FrameDeadline` + `StdinPump` (shared from
  `serve::transport` inside `nile-cli`, adapted in `nile-mcp`).
- Update the protocol pitfall timeout ownership/guard text; verify and close
  the ticket without running the quick gate.

## Outcome
Landed on `fix/audit-s09-protocol`, commits `49b2e29d`, `1810a042`,
`3f3a4ec5`, `3a8ef218`, `c692b35e` plus this close commit:
- `1810a042` (F01.1): `serve::events::drain_writer` waits `STDIO_WRITER_DRAIN`
  for queued replies via `JoinHandle::is_finished`, then detaches a writer
  still blocked in `write_all`; the existing full-queue `WouldBlock` path keeps
  detaching immediately. Guard: `serve_protocol::stdio_large_reply_with_unread_stdout_exits`
  (600-asset project.show > stdout pipe buffer, then a partial frame).
- `3f3a4ec5` (F01.2): `client_from_stream` and `nile-mcp` main set
  `set_write_timeout` alongside `set_read_timeout` (nile-mcp exposes
  `NILE_MCP_WRITE_TIMEOUT_MS`); a timed-out write is fatal and marks the remote
  session failed. Guard: `session::remote::tests::a_stalled_reader_times_out_the_client_write`.
- `3a8ef218` (F01.3): `nile mcp` reuses `serve::transport::{FrameDeadline, StdinPump}`;
  `nile-mcp` has an adapted `src/stdio.rs` pump/deadline, keeping timeout
  ownership out of `nle-protocol`. Guards: both
  `mcp_partial_frame_cannot_wedge` process tests; normal EOF/malformed MCP
  tests unchanged.
- `c692b35e` (F01.4): `docs/pitfalls/protocol.md` names the actual front-end
  timeout owners/guards and adds `serve_protocol.rs`/`serve_socket_backpressure.rs`
  to the Serve guard list; `PITFALLS.protocol.012` statement/enforced_by
  refreshed.

Verification (final tree): `serve_protocol` 15 passed, `serve_socket_backpressure`
1 passed, `mcp` 4 passed, `session::remote::tests` 3 passed, `nile-mcp` bridge
5 passed (28 total, 0 failed); `cargo clippy -p nile -p nile-mcp --all-targets
-- -D warnings`, `cargo fmt --all -- --check`, `scripts/line-budget.sh`,
`scripts/complexity-budget.sh`, `scripts/doc-budget.sh`, `scripts/standards.sh`,
`scripts/standards-boundaries.sh` (plus `--self-test`), `scripts/tickets.sh
check` and `git diff --check` passed. Quick gate (`scripts/check.sh --quick`)
was not run per slice instruction; primary session runs it before merge.
- Quick gate (`scripts/check.sh --quick`): 5,100 passed, 0 failed, 0 ignored.

### Review follow-ups
- F01.1 (drift, `f085c4aa`): `crates/nle-protocol/src/transport/mod.rs` module
  doc now states the current ownership rule: read+write socket timeouts,
  MCP/stdio front-end pump + partial-frame deadline, protocol crate stays
  timeout-free.
- F02.1 (risk, `41af6b41`): writer output is flushed in 512-byte
  (`PIPE_BUF`) chunks with an `AtomicU64` flushed-byte progress counter;
  `drain_writer` resets its idle grace when progress advances and detaches
  only after `STDIO_WRITER_DRAIN` without progress. Guards:
  `serve_protocol::stdio_slow_reader_receives_whole_reply` (slow reader over
  >2 s gets the whole JSON reply with all pooled assets) and existing
  `stdio_large_reply_with_unread_stdout_exits`.
- F03.1 (risk, `0f81033f`): `nile_mcp_bounds_server_write_timeout` stops
  `nile serve` with SIGSTOP, sends a 2 MiB `listen_levels` request through a
  `NILE_MCP_WRITE_TIMEOUT_MS=100` bridge, and asserts the fast tool error plus
  non-success exit; shared server/signal helpers kept `bridge.rs` under cap.
- Follow-up verification: `serve_protocol` 16 passed, `serve_socket_backpressure`
  1 passed, `mcp` 4 passed, `session::remote::tests` 3 passed, `nile-mcp`
  bridge 6 passed (30 total, 0 failed); clippy, fmt, line/complexity/doc/
  standards (and boundaries self-test)/tickets/diff checks passed. Quick gate
  was not rerun per follow-up instruction; primary reruns it.
- F03.1 flake fix (`02ef76c4`): the quick gate saw `BrokenPipe` writing the
  2 MiB MCP request because `StdinPump` returned `WouldBlock` between chunks
  and `FrameDeadline` slept its 100 ms poll, letting the 5 s partial-frame
  deadline expire under load. Both front-end pumps now wait up to 50 ms for
  the next chunk before `WouldBlock`; the guard uses a fake hello server that
  stops reading after the handshake, a prewritten stdin file (no parent pipe
  write race), and a 5 s reply bound. Verified it fails without
  `set_write_timeout`; `cargo test --locked --offline -p nile-mcp --test bridge
  -- --test-threads=1` passed 6/6, the guard passed 10/10 repeats and the
  parallel bridge run passed 6/6; `serve_protocol` 16, `mcp` 4,
  `serve_socket_backpressure` 1, clippy/fmt/budgets/standards/boundaries/
  tickets/diff checks passed. Quick gate (`scripts/check.sh --quick`): 5,100
passed, 0 failed, 0 ignored.
- F04.1 (risk, `2a159d4a`): `stdio_slow_reader_receives_whole_reply` now uses
  a 300-asset (>128 KiB) reply and reads 512 bytes every 200 ms for 2.6 s,
  asserting the child stays alive while the writer makes progress, then drains
  quickly and checks all assets including the final `/media/0299-` marker.
  Reverting `drain_writer` to the old fixed 2 s deadline fails at 2.43 s.
  Verification: `serve_protocol` 16 passed; guard 8/8 exact repeats; fmt,
  line/complexity/doc/standards/tickets/diff checks passed; quick gate
  (`scripts/check.sh --quick`) 5,100 passed, 0 failed, 0 ignored.
