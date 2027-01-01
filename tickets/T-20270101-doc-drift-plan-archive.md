kind: ticket
status: proposed
area: docs
branch:
parent:
blocked-by:

# Clean up main.rs doc drift and archive landed PLAN.md backlog

## Context
Two small doc/comment drift items accumulated during rapid iteration:
- `crates/nle-cli/src/main.rs:3-5` still states `M2 status: interactive editor...`,
  even though M6+, project v37/history v40, experts and MCP have landed.
- `crates/nle-cli/src/main.rs:45-47` documents `say!` as `so say! *panics* on the
  broken pipe; ... Same syntax as say!` — a leftover search-and-replace from
  `println!`.
- `PLAN.md:10` ("Next up") has grown into a single ~4,000-character changelog
  paragraph listing ~25 already-landed tickets, burying what is actually next.

## Acceptance
- [ ] `crates/nle-cli/src/main.rs` crate-level doc reflects the current architecture
      without stale milestone status, and the `say!` doc comment accurately names
      `println!` where it explains broken-pipe panics.
- [ ] Already-landed ticket summaries in `PLAN.md`'s "Next up" paragraph are moved
      into `docs/history.md`, leaving `PLAN.md` concise and focused on the forward
      roadmap (respecting `scripts/doc-budget.txt` ceilings).
- [ ] `scripts/doc-budget.sh`, `scripts/docs-paths.sh`, `scripts/tickets.sh check`
      and `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps` pass.

## Plan
- Update the top-level doc comment and `say!` doc comment in
  `crates/nle-cli/src/main.rs`.
- Move the landed summary sentences from `PLAN.md` line 10 into the appropriate
  section of `docs/history.md`, keeping every `T-...` ticket reference intact so
  `scripts/tickets.sh check` resolves them.
- Ratchet `scripts/doc-budget.txt` downward for `PLAN.md` if appropriate, or verify
  both `PLAN.md` and `docs/history.md` stay within budget.

## Outcome
