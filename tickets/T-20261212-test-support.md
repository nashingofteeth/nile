kind: ticket
status: active
area: tooling
branch: refactor/test-support
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness

# One test-support module per crate instead of copy-pasted fixtures

## Context

Roughly half of the Rust in the tree is tests, and a token/window scan finds
1,989 duplicate 7-line windows. The repeated blocks are fixture construction,
not assertions: `Project::new` + fps + one asset + clips appears independently
in `edit/tests/mod.rs`, `extend.rs`, `graph/tests/effects.rs`,
`proxy/tests/mod.rs`, `tui/tests/*`, and `nle-protocol/tests/common/`.
`probe_report` alone is re-declared in several crates, with the same 320×240
h264 + 48 kHz stereo shape and small duration changes.

The cost is not only lines: a fixture fix (a new required `Clip` field, a
format bump) lands in many places, and the copies drift in subtle ways. The
goal is fewer copies, **not** fewer distinguishing cases: `AGENTS.md`
explicitly warns that a one-item fixture where id == index hides id-vs-index
bugs.

**Measured re-scope.** The shared probe builder is ~300 documented lines and
the probe copies it replaced were ~300, so the net is a few hundred lines,
not the original 2,000 estimate: the 1,989 duplicate windows were mostly
assertion bodies and single-line validation fixtures, not setup. This slice
therefore lands as fixture centralization with a recorded delta; the
project-scaffold and expert-test migrations are a later, separately measured
slice.

## Acceptance

- [ ] `cargo test --workspace` is green and the `test result:` totals are
      equal to the T1 baseline (moved tests count; deleted assertions do not).
- [ ] `cargo test -p nile --no-default-features` is green.
- [ ] The shared builders live behind a non-default `testing` feature in
      `nle-core` (and the equivalents below); the normal dependency graph and
      `Cargo.lock` are unchanged.
- [ ] The net line delta against the `b194b192` base is recorded in
      `## Outcome`; the original −2,000 estimate assumed the duplicate
      windows were fixtures, but most were test bodies. A measured,
      documented delta replaces it, and no assertion is deleted to force a
      number.
- [ ] The migrated crates have no local `probe_report`/`probe_size`/
      `fake_probe` body left: only the shared `testing` definitions and thin
      one-line wrappers remain. Expert tests are explicitly out of this slice
      (they have no `testing` dev-dependency yet).
- [ ] At least one two-asset/two-clip test per battery still uses the
      distinguishing fixture, not the convenience one.

## Plan

1. Add `crates/nle-core/src/testing.rs`:
   `#[cfg(any(test, feature = "testing"))] pub mod testing;` with a
   `TestProject` builder (`fps`, `video(w,h)`, `audio_layout`), `probe_report`,
   `clip`/`gap` constructors, and a few named projects (`two_clip_project`,
   `blend_pair`, `leading_gap`). Feature-gate the module; `nle-core` has
   `#![warn(missing_docs)]`, so document the public surface.
2. Let `nle-ffmpeg` and `nle-cli` dev-depend on `nle-core` with
   `features = ["testing"]`. Dev-dependency feature unification keeps the
   normal build unchanged. If a builder needs CLI-only types, add a small
   `tests/common` helper instead of widening `nle-core`.
3. Migrate one crate at a time, smallest first: `nle-ffmpeg` graph tests,
   then `nle-core` edit/project/action tests, then `nle-cli` TUI/proxy/preview
   tests, then `nle-protocol`. Keep edits mechanical; do not rewrite
   assertions or merge distinct cases.
4. Fold `serve_*` duplicate scaffolding (the `Guard(Option<Child>)` and
   `wait_for_socket` blocks) into `crates/nle-cli/tests/common/`. That code is
   already in `common`, so the copies are also a correctness risk.
5. Delete the old local helpers only after every caller moved; let the
   compiler prove it.

**Rust teaching point:** `#[cfg(test)]` versus a feature-gated support module,
dev-dependency feature unification, builder APIs and `impl Default`, and why
sharing setup is not sharing expectations.

## Outcome

Pending.
