kind: ticket
status: active
area: tooling
branch: refactor/api-surface
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness

# Retire test-only production surface and shrink the public API

## Context

The tree carries 40 `#[allow(dead_code)]`. Six of them are production
`Session` methods (`apply`, `undo`, `redo`, `can_undo`, `can_redo`,
`edit_tracks` in `crates/nle-cli/src/session/edit.rs`) whose comment says
"test fixtures and direct-only paths": they exist so unit tests can drive the
direct backend, but they widen the real session API and hide the fact that
the remote backend refuses them.

Eight more are `#[cfg_attr(not(feature = "tui"), allow(dead_code))]` on whole
modules in `main.rs` (`preview`, `proxy`, `keyframes`, `filmstrip`,
`thumbnails`, `waveform`). The headless build compiles the monitor stack and
silences the warning instead of gating the code. `nle-core` exposes 694 `pub`
items; some are re-exported "just in case" and have no cross-crate caller.

This slice removes the allowances rather than suppressing them. It does not
change any command, key, wire shape or project file.

## Acceptance

- [ ] `cargo clippy --locked --all-targets -- -D warnings` and
      `cargo clippy --locked -p nile --no-default-features --all-targets --
      -D warnings` are clean **without** the removed allowances.
- [ ] `grep -r 'allow(dead_code)' crates --include='*.rs' | wc -l` is ≤ 10,
      and no `cfg_attr(not(feature = "tui"), allow(dead_code))` remains.
- [ ] Every headless command that used a now-gated module still works:
      `nile cache prune --dry-run`, `nile edl`, `nile frames --help` and
      `nile report --help` at minimum (smoke-run the argv, not just compile).
- [ ] The remaining `pub` items in `nle-core`/`nle-ffmpeg` are listed in
      `## Outcome` with either a cross-crate caller or a documented reason.
- [ ] `cargo doc --locked --no-deps` with `-D warnings` is green.
- [ ] Test totals are unchanged; no test was deleted to remove an allowance.

## Plan

1. **Session test API.** Move the six direct-only methods to a
   `#[cfg(test)]` extension block (`impl Session { … }`) or the test-support
   module from T2. Unit tests in `src/` can still call them; production code
   cannot. Keep the remote-refusal tests explicit.
2. **Headless modules.** Extract the cache-prune surface (`prune`, path
   helpers) into a small always-compiled module (e.g. `cache_prune.rs`), then
   gate `preview`, `proxy`, `keyframes`, `filmstrip`, `thumbnails` and
   `waveform` with `#[cfg(feature = "tui")]`. Remove the `cfg_attr` lines and
   prove the headless clippy run is clean. If a headless command genuinely
   needs a render helper, move that helper, not the whole module.
3. **Public API audit.** Build the caller list mechanically: grep
   `nle_core::` and `nle_ffmpeg::` uses in the other crates, plus the expert
   crates and docs examples. For every `pub use` in `nle-core/src/lib.rs`
   with no caller, demote to `pub(crate)` or delete; do the same for module
   `pub fn`s. Do not demote types that appear in serialized payloads or in
   the protocol crate's public signatures.
4. Re-run the headless commands from Acceptance, then the full gate.

**Rust teaching point:** `pub(crate)`/`pub(super)` as design tools; dead-code
warnings as feedback rather than noise; feature gating and the
`--no-default-features` build; the difference between "public for tests" and
"public API".

## Outcome

Pending.
