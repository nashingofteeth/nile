kind: ticket
status: active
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
- [ ] F01.1: stdio shutdown never blocks forever on a writer stuck mid-write;
      `stdio_large_reply_with_unread_stdout_exits` passes.
- [ ] F01.2: client writes are bounded by a socket write timeout and a timed-out
      write marks the connection failed; `a_stalled_reader_times_out_the_client_write`
      passes.
- [ ] F01.3: `nile mcp` and `nile-mcp` enforce the MCP stdio partial-frame
      deadline while preserving normal EOF/malformed input;
      `mcp_partial_frame_cannot_wedge` passes in both front-ends.
- [ ] F01.4: protocol pitfall transport/serve guard pointers name the actual
      front-end transports and guards.
- [ ] Focused tests, existing serve/socket/MCP/remote tests, fmt, line,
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
Pending.
