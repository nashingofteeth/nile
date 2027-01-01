kind: ticket
status: active
area: tooling
branch: fix/remove-prod-unwraps
parent:
blocked-by:

# Eliminate the last two production .unwrap() calls in TUI info panel

## Context
Across ~156k lines of production Rust in `crates/` and `experts/`, there are zero
`unsafe` blocks, zero `panic!()`/`todo!()` macros, and only two `.unwrap()` calls:
`crates/nle-cli/src/tui/panels/info.rs:42-43` inside `clip_line`.

Both unwraps currently rely on `clip_under(&app.project, t, app.active())` having
returned `Some(c)`, and they also redundantly recompute `grid_time` and
`track.index_at(...)` to recover the segment start and end.

## Acceptance
- [ ] `crates/nle-cli/src/tui/panels/info.rs` no longer calls `.unwrap()` (returns
      the segment span alongside the clip or uses `let ... else` / `and_then`
      without panicking).
- [ ] Zero `.unwrap()` calls remain in production Rust under `crates/` and
      `experts/` (excluding `#[cfg(test)]` and test files).
- [ ] Existing TUI info-panel tests pass (`cargo test --locked -p nile tui`) and
      `scripts/check.sh --quick` passes.

## Plan
- Introduce or reuse a small helper (or update `clip_under` / add a span helper in
  `crates/nle-cli/src/tui/actions/` or `info.rs`) that resolves `(clip, start, end)`
  in a single lookup without `.unwrap()`.
- Rust concept to highlight: **carrying proof in return types** (returning the
  resolved span with the matched value instead of re-querying and `.unwrap()`-ing
  a known-present `Option`).

## Outcome
