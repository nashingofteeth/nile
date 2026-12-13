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

- [x] `scripts/complexity-budget.sh` is in `scripts/check.sh` after
      `line-budget.sh` and fails the gate on:
      - a function longer than its recorded limit,
      - a new `pub` item in a file over its recorded count,
      - a new `#[allow(dead_code)]` in any crate.
- [x] Prove each failure locally with a throwaway edit, then revert.
- [x] The current tree passes with the baseline captured by this ticket; the
      baseline file may only shrink on later edits (`--update` refuses to
      raise a value, matching `line-budget.sh`).
- [x] The script is dependency-free (git + awk/grep; no Python requirement)
      and runs in under a second on a warm checkout.
- [x] `scripts/check.sh --quick` is green and its output names the one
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

Landed as `scripts/complexity-budget.sh` + `scripts/complexity-budget.txt`,
wired into `scripts/check.sh` right after `line-budget.sh` (with its own
`--self-test`), and listed in `scripts/shellcheck-targets`. It is one
`git ls-files | xargs awk` pass (~0.28 s warm) and needs no Python.

- **Production boundary:** `crates/**`, excluding `tests/` and `tests.rs`
  paths and test-only `#[cfg(test)]` / `#[cfg(all(test, …))]` blocks
  (brace-aware). `cfg(any(test, feature))` stays production because the
  feature build compiles it. `allow(dead_code)` is counted in every crate
  file, including the two test harnesses, so it can only ever go down.
- **Checks:** a function over its recorded limit (new ≤120 lines), a file
  over its recorded `pub` count (new ≤40), and a per-file dead-code
  allowance over its recorded count (new = 0). The 43-entry baseline is 37
  functions, 2 files (`nle-core/src/lib.rs` 41, `nle-protocol` transport
  client 43) and the four known allowances.
- **Scanner:** braces are counted outside strings, chars, raw strings and
  comments, so JSON `"}"` literals cannot skew a span; bodyless trait `fn`
  declarations are not treated as bodies; `pub async/unsafe/extern fn` and
  multi-lint `#[allow(…, dead_code, …)]` are recognised.
- **Ratchet:** `--update` refuses to raise an entry or add one (only
  `--print` seeds a first baseline); the refusal is covered by `--self-test`
  in a throwaway git repo, along with the scanner edge cases above and
  "narrowed baseline fails" / "lowering is allowed".
- **Proof:** a throwaway `let` in `main` failed at 474 > 473, a `pub struct`
  in `nle-core/src/lib.rs` at 42 > 41, and an `#[allow(dead_code)]` in
  `edl.rs` at 1 > 0; all reverted, then `complexity-budget: ok (43 entries)`.

Review follow-ups (all fixed): test-module `tests.rs` files are excluded from
production; an in-function `#[cfg(test)]` block no longer truncates its
function; the brace scan is literal/comment-aware; bodyless declarations no
longer create phantom functions; `pub async` and multi-lint allows count; the
script is in the shellcheck list. One known limit: function identity is
`path + name`, so two over-cap same-named methods in one file share a limit
(none today).

`scripts/check.sh --quick` is green with the new steps (3,454 passed). This is
the last slice: after merge, the baseline only shrinks; a future feature that
needs a longer function or a dead-code allowance must lower another entry or
move the code.
