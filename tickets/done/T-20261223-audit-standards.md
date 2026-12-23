kind: ticket
status: done
area: tooling
branch: fix/audit-standards
parent:
blocked-by:

# Audit fixes: standards registry integrity and boundary guards

## Context

Audit pin `d74939b9` S21 findings F21.1-F21.8:

- Registry bullet coverage is vacuous after prose collapse; removing a rule
  still passes, and statements include fragments/stubs or truncated ellipses.
- Boundary guards miss test-code substrings for mpv, let-only taint, nonliteral
  spawns, crate-root build scripts and grouped/aliased imports.
- Transition rules all share an anchor-level test list instead of per-rule
  guards; the invariant verifier skips static effects on cross-gap sides.

## Acceptance

- [x] Required rule ids are locked; dropping any rule fails `standards.sh`.
      No stub/short/ellipsis statements remain; statements are complete rules.
- [x] `standards-boundaries.sh` checks production mpv `spawn_args`, const/static
      taint, nonliteral ffmpeg/ffprobe/mpv spawns, crate-root build.rs and
      grouped/aliased imports; self-tests and contract tests cover each case.
- [x] Transition rules map to their actual per-rule test guards.
- [x] `Project::invariants` compares static effects on distant cross-gap clips
      for both outgoing and incoming sides, with regression tests.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Add a tracked required-id lock checked by `standards.sh`; strengthen statement
  validation and rewrite fragment/ellipsis statements into complete rules.
- Harden boundary scanning and add fixture tests in the shell self-test and
  `scripts/tests/test_standards_maintenance_contract.py`.
- Map transition rules to per-rule guard tests and add contract coverage.
- Compare static effects on matched cross-gap candidates and test both sides.
- Commit, gate, review and close.

## Outcome

Completed on `fix/audit-standards`, commits `2fe5af99`, `00609c37`, `1c3a7c8a`:
- Required rule ids locked in `scripts/standards-required.txt`; docs coverage
  enforced; statements require six+ words and no ellipses, with all remaining
  fragments rewritten; transition rules cite per-rule guard tests including
  `effects.rs` and `.017`.
- Boundary guards check production `spawn_args`, const/static taint, nonliteral
  ffmpeg/ffprobe/mpv spawns, crate-root `build.rs`, grouped/aliased imports;
  fixture contract tests and self-tests cover each failure.
- `Project::invariants` compares static effects on distant cross-gap
  transition sides for outgoing and incoming paths with regression tests.
- Gate at `1c3a7c8a`: 4,616 passed (3,685 default + 931 headless), 0 failed /
  0 ignored; rustdoc, budgets, standards, docs paths and release demo passed;
  local `shellcheck` unavailable. Review clean after F01.1/F02.1/F03.1 fixes.

Deferred: deeper audit of remaining transition/paragraph rule tests beyond
`.005`/`.017` per reviewer deferral; audit slice findings F21.1–F21.8 resolved.
