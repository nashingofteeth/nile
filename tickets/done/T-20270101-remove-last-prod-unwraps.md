kind: ticket
status: done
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
- [x] `crates/nle-cli/src/tui/panels/info.rs` no longer calls `.unwrap()` (returns
      the segment span alongside the clip or uses `let ... else` / `and_then`
      without panicking).
- [x] Zero `.unwrap()` calls remain in production Rust under `crates/` and
      `experts/` (excluding `#[cfg(test)]` and test files).
- [x] Existing TUI info-panel tests pass (`cargo test --locked -p nile tui`) and
      `scripts/check.sh --quick` passes.

## Plan
- Introduce or reuse a small helper (or update `clip_under` / add a span helper in
  `crates/nle-cli/src/tui/actions/` or `info.rs`) that resolves `(clip, start, end)`
  in a single lookup without `.unwrap()`.
- Rust concept to highlight: **carrying proof in return types** (returning the
  resolved span with the matched value instead of re-querying and `.unwrap()`-ing
  a known-present `Option`).

## Outcome

Closed on `fix/remove-prod-unwraps` (`0f333a1f`): `clip_under_span` in
`crates/nle-cli/src/tui/actions.rs` resolves `(clip, start, end)` in one
lookup, and `panels/info.rs` renders the clip line from it, so the last two
production `.unwrap()` calls are gone (production scan excluding test files
and inline `#[cfg(test)]` finds zero). Added the focused TUI render test
`info_clip_line_carries_the_segment_span_without_unwrapping`.

Gate: `scripts/check.sh --quick` passed `5208 passed, 0 failed, 0 ignored`
(4140 default + 1068 headless); local shellcheck skipped (CI runs it).

Deviations/residual risk: `clip_under_span` keeps the existing unchecked
rational addition pattern (`start + clip.duration()`, same value the old
`track.segments[si].duration()` produced) so no new overflow behaviour is
introduced; no public API change (`pub(crate)` helper); the production
`.unwrap()` scan excludes test files and inline `#[cfg(test)]` blocks.
