kind: ticket
status: done
area: tooling
branch: fix/macos-socket-backpressure

# Set backpressure read timeout before the server closes on macOS

## Context
CI run 53106443537 macOS quick gate failed in
`serve_socket_backpressure::socket_backpressure_does_not_wedge_a_connection` at
`set_read_timeout(...).unwrap()` with `Os { code: 22, InvalidInput }` after the
server closed the stalled connection; macOS rejects `SO_RCVTIMEO` on the shut
down socket.

## Acceptance
- [x] Read timeout is set on the fresh connection before the write flood.
- [x] Focused test passes; fmt/clippy/tickets pass.

## Plan
Move `set_read_timeout` to immediately after `connect`, with rationale; keep
the rest of the backpressure test unchanged.

## Outcome

Moved `set_read_timeout` before spawning the flood writer so macOS never calls
`SO_RCVTIMEO` on a peer-shut-down socket. Focused
`cargo test -p nile --test serve_socket_backpressure` passed (1 passed, 0
failed, 0 ignored); fmt and diff check pass.
- Quick gate (`scripts/check.sh --quick`, includes clippy):
  5,182 passed, 0 failed, 0 ignored (EXIT 0).
