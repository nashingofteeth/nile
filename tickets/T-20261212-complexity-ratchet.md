kind: ticket
status: active
area: tooling
branch: chore/complexity-ratchet
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness, T-20261212-test-support, T-20261212-api-surface, T-20261212-cli-cmd-schema, T-20261212-edit-twins

# Ratchet the complexity the line budget cannot see

## Context

`scripts/line-budget.sh` caps a file at 800 code lines and grandfathers the
rare overshoot in `scripts/line-budget.txt`; it may only shrink. That catches
file sprawl but not the shapes that made this plan's slices worth doing:

- a 475-line `main` match and a 440-line `to_action` are legal today;
- 694 `pub` items in `nle-core` are legal today;
- 40 `#[allow(dead_code)]` are legal today.

Without a ratchet, the next feature grows them back. Clippy's
`too_many_lines` is pedantic and is not enabled, and it cannot express a
per-file baseline that only shrinks. A tiny repo-owned gate can.

## Acceptance

- [ ] `scripts/complexity-budget.sh` is in `scripts/check.sh` after
      `line-budget.sh` and fails the gate on:
      - a function longer than its recorded limit,
      - a new `pub` item in a file over its recorded count,
      - a new `#[allow(dead_code)]` in any crate.
- [ ] Prove each failure locally with a throwaway edit, then revert.
- [ ] The current tree passes with the baseline captured by this ticket; the
      baseline file may only shrink on later edits (`--update` refuses to
      raise a value, matching `line-budget.sh`).
- [ ] The script is dependency-free (git + awk/grep; no Python requirement)
      and runs in under a second on a warm checkout.
- [ ] `scripts/check.sh --quick` is green and its output names the one
      reason for the check.

## Plan

1. Pick the measurement boundary. Production Rust only: exclude `tests/`
   paths and `#[cfg(test)]` modules (brace-aware), so a large test does not
   trip a production limit. Document the filter in the script header.
2. Baseline file `scripts/complexity-budget.txt`, one line per finding:
   `path kind limit` (e.g. `crates/nle-cli/src/main.rs fn 480`). Sort it.
   Use the T1 measurement to seed it; after each sibling ticket lands, run
   `--update` to lower entries and drop the ones that no longer exceed the
   new cap.
3. Set the new-file caps deliberately: a new function ≤120 lines, a new file
   ≤40 `pub` items, zero new `#[allow(dead_code)]`. Existing entries are the
   debt, not the target.
4. Implement `--update` so it only lowers/removes, mirroring
   `scripts/line-budget.sh` (including the refusal to add or raise). Add a
   self-test for that refusal, like `tickets.sh --self-test`.
5. Wire it into `scripts/check.sh` and add one line to `docs/history.md`
   when it lands. If clippy's `too_many_lines` can express the function part
   more cheaply, use it for the global cap and keep the script for the
   per-file/public/allow counts; do not require a new dependency.

**Rust teaching point:** shape rules as tests; ratchets instead of big-bang
cleanups; what clippy's `too_many_lines` can and cannot see; why a gate that
cries wolf is worse than no gate.

## Outcome

Pending.
