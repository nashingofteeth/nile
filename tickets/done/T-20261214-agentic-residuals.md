kind: ticket
status: done
area: protocol
branch: fix/agentic-residuals
parent:
blocked-by:

# Close the agentic-protocol residuals

## Context

`T-20261213-agentic-protocol-hardening` closed with four recorded residuals:
a server restart (or a one-shot CLI yank) leaves the persisted register
ownerless, so any connection may paste it; `action.preview`/`intent.preview`
skip the register-owner check, so another client can read the register
through the preview diff; `nile mcp` has no connection id, making the owner
check vacuous there; and the AGENTS lock rule does not name the approved
`--stdio --no-lock` exception.

## Acceptance

- [x] AGENTS' "one interactive session" bullet names `--stdio --no-lock` as
      the explicit pipe/test opt-out (approved).
- [x] A register loaded from disk (startup or a foreign CLI yank) is owned by
      the reserved sentinel `0`, not ownerless; no connection may paste it
      until a connection yanks it. A fresh register with no owner still
      accepts anyone.
- [x] `action.preview` and `intent.preview` refuse a register paste by a
      non-owner with `-32602` `kind: register_owned`.
- [x] `nile mcp` builds its handler with a connection id so the register
      owner check is live there too.
- [x] `serve::tests::ownership` and `serve_ownership` cover the persisted
      owner, the zero-id refusal, both previews and a self-owned register.
- [x] `docs/pitfalls/protocol.md` explains the `0` sentinel and preview
      refusal.

## Plan

- Keep `0` as the reserved "file writer / previous session" owner: bus ids
  start at 1, so comparing `owner != client` already refuses it.
- `Session::has_register()` seeds the startup owner; adopting a foreign
  register sets the owner to `0` instead of clearing it.
- Preview reuses `check_register_actions` (read-only, no event/save).
- `build_read_only_handler` stamps `client: Some(1)` for its single MCP
  session.

## Outcome

- AGENTS' lock bullet now names `--stdio --no-lock` as the approved pipe/test
  exception.
- A persisted register, or one adopted from a one-shot CLI yank, is owned by
  the reserved sentinel `0`; every live connection must yank before pasting.
  `hello.register_owner` shows `0`; a fresh register with no owner still
  accepts any connection. `Session::has_register` seeds startup.
- `action.preview` and `intent.preview` run the same register-owner guard
  (and the explicit-paste-id guard) before simulating; the guard covers
  `PasteRange` and both the primary and alternate intent actions.
- `nile mcp`'s single in-process handler gets client `1`, so its owner check
  is live.
- Tests: `serve::tests::ownership` (persisted/MCP owner, zero-owner and range
  preview/apply refusals, foreign adoption and clear) and `serve_ownership`
  (CLI yank while served, action/intent/alternate preview and apply refusals).
- Docs: `docs/pitfalls/protocol.md` names the `0` sentinel, preview guard and
  MCP client id.

Review S01 closed the remaining holes: MCP now stamps client 1, a CLI yank is
detected before the reload re-baselines the register, `PasteRange` and intent
alternates share the guard, a foreign clear leaves no owner, and the tests
exercise each path. The final gate reported **3652 passed** (2946 default +
706 headless), with release/install/demo.
