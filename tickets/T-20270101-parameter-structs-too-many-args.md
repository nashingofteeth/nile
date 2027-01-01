kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Replace #[allow(clippy::too_many_arguments)] with typed parameter structs

## Context
`docs/rust-notes.md` explicitly recommends grouping 7+ arguments into a typed
parameter struct instead of suppressing `clippy::too_many_arguments`. Today, 46
production sites still carry `#[allow(clippy::too_many_arguments)]`, clustered in:
- `crates/nle-ffmpeg/src/graph/` (8)
- `crates/nle-core/src/edit/` (6)
- `crates/nle-core/src/action/` (5)
- `crates/nle-core/src/expect/` (5)
- `crates/nle-protocol/src/*_client.rs` (6)
- `crates/nle-cli/src/{cmd,serve,preview,tui}/` (8)
- `experts/clip/src/{judge,plan}/` (4)
- `crates/nle-core/src/{document,otio_export.rs,perceive.rs}` (4)

Replacing these with named request/context structs improves call-site readability,
prevents argument-order bugs (especially for repeated `bool`/`f64`/`usize` params),
and aligns the codebase with its own Rust learning note.

## Acceptance
- [ ] Every `#[allow(clippy::too_many_arguments)]` in production code is replaced
      by a small named parameter/context struct (or split into child slices per
      crate if too large for one PR).
- [ ] `cargo clippy --locked --all-targets -- -D warnings` and headless clippy
      pass with zero `clippy::too_many_arguments` allowances in production code.
- [ ] `scripts/complexity-budget.sh` and `scripts/check.sh --quick` pass; no
      public wire/CLI behavior changes.

## Plan
- Tackle crate-by-crate in reviewable commits (`nle-core`, `nle-ffmpeg`,
  `nle-protocol`, `nle-cli`, `experts/clip`), keeping internal parameter structs
  `pub(crate)` unless part of a public API.
- Prefer borrowed fields (`&'a Project`, `&'a Path`) on short-lived request structs
  to avoid extra clones.
- Rust concept to highlight: **typed parameter structs & lifetime-borrowed
  context views** (replacing positional booleans/indices with self-documenting
  named fields, and making illegal/swapped argument orders harder to write).

## Outcome
