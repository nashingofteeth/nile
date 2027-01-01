kind: ticket
status: proposed
area: protocol
branch:
parent:
blocked-by:

# Clarify and consolidate the dual MCP surfaces (nile mcp vs nile-mcp)

## Context
The workspace currently ships two distinct MCP entrypoints with nearly identical
names:
- `nile mcp` (`crates/nle-cli/src/mcp/`): an in-process read/write editor adapter
  that acquires `serve.lock` as `Owner::Mcp` and owns a `ServeHandler`.
- `nile-mcp` (`crates/nile-mcp/`): a standalone read-only review/perception bridge
  that connects over Unix socket to an already-running `nile serve` without taking
  a lock.

While the split is documented inside `crates/nle-cli/src/mcp/mod.rs`, the
near-identical names (`nile mcp` vs `nile-mcp`) are easy for users and agent
configs to confuse, and both maintain separate stdio framing, protocol-version
negotiation, and MCP tool-dispatch boilerplate.

## Acceptance
- [ ] Decide and document the canonical user-facing names/roles for the
      read-only review bridge vs the read/write editor adapter (e.g., whether to
      keep both, rename for clarity, or fold shared MCP framing into a shared
      internal helper/crate without violating boundary rules).
- [ ] Eliminate duplicated MCP JSON-RPC framing / `FrameDeadline` / `StdinPump` /
      protocol-version negotiation logic between `crates/nle-cli/src/mcp/` and
      `crates/nile-mcp/` where boundaries permit (keeping `nile-mcp` free of
      `nle-expert-kit` and direct project locks).
- [ ] Update `README.md`, `docs/cli.md`, `docs/pitfalls/protocol.md`, and help
      output so the difference and when to use each surface is unmistakable.
- [ ] Both MCP test suites and `scripts/check.sh --quick` pass.

## Plan
- Audit the overlapping code between `crates/nle-cli/src/mcp/` and
  `crates/nile-mcp/src/` (`stdio.rs`, JSON-RPC envelope handling, version list,
  error formatting).
- Settle the naming/CLI decision with the user before changing any CLI verb or
  installed binary name (`scripts/install.sh`, `tests/` parity goldens).
- Extract shared pure MCP framing/protocol types if worthwhile (e.g., under a
  small module in `nle-protocol` or a dedicated thin crate if approved), keeping
  the read-only vs lock-owning write distinction strict and tested.

## Outcome
