kind: ticket
status: done
area: tooling
branch: fix/audit-s05-transitions
parent:
blocked-by:

# Fix S05 transition retime refusal and guard-doc drift

## Context
The 2026-12-31 S05 audit of transitions found two issues:
- F05.1: `retime_outgoing_side` calls `timeline_offset_of` and
  `retime_incoming_side` calls `timeline_offset_of` plus raw
  `c.duration() - ...`; a hostile-but-validated rational past
  `retime_side_cuts` panics via `offset_of_source` expect (or raw `Ratio`
  subtraction) instead of returning a typed refusal.
- F05.2: `docs/pitfalls/transitions.md`'s guard list omits
  `crates/nle-core/src/edit/tests/matrix.rs` and
  `crates/nle-core/src/edit/tests/clip/delete.rs`, the actual guards for
  delete-a-side matrix `PITFALLS.transitions.008`–`.011`.

## Acceptance
- [x] F05.1: transition retime side offset/cut math uses checked helpers and
      refuses hostile rationals with typed `EditError::TooLong` (no
      `timeline_offset_of` panic or raw `Ratio` subtraction in either side);
      normal retime semantics/tests stay unchanged, and
      `retime_transition_refuses_a_hostile_denominator_instead_of_panicking`
      reproduces and pins the hostile validated fixture.
- [x] F05.2: `docs/pitfalls/transitions.md` guard list names the delete matrix
      and clip delete test files within the doc budget; docs paths,
      standards, tickets and diff checks pass.
- [x] Focused core tests, `nle-core` lib tests, clippy/fmt/line/complexity/
      doc/standards/tickets/diff checks pass; quick gate left to the primary
      session after merge.

## Plan
- Replace outgoing/incoming side timeline-offset arithmetic with checked
  source-offset helpers mapped to `TooLong(MAX_TIMELINE_SECONDS)`.
- Add the hostile-denominator rational guard in `edit/tests/rational.rs`.
- Add the two guard files to the transitions pitfalls guard list and pin the
  list with a maintenance contract test.
- Run focused and full automated checks, then close the ticket.

## Outcome
- Branch `fix/audit-s05-transitions`, base `95e1d098`; commits `c3bd5ee4`
  (claim), `161868e5` (checked retime side offsets and hostile guard),
  `189c219a` (guard doc list and contract test), plus this ticket-close
  commit.
- F05.1: `retime_outgoing_side` now computes its trimmed clip duration with
  `checked_offset_of_source(c.asset_in, c.speed, new_in)` and
  `retime_incoming_side` computes its remaining clip duration with
  `checked_offset_of_source(new_out, c.speed, c.asset_out)`, mapping `None`
  to `EditError::TooLong(MAX_TIMELINE_SECONDS)`. This removes the
  `timeline_offset_of` expect panic and the raw `Clip::duration()` subtraction
  while preserving normal retime behavior. Guard
  `edit::tests::rational::retime_transition_refuses_a_hostile_denominator_instead_of_panicking`
  builds the validated/invariant-passing `d=2_000_000_033` fixture and proves
  `retime_transition_on(..., 1/30)` returns typed `TooLong`.
- F05.2: `docs/pitfalls/transitions.md` guard list now names
  `crates/nle-core/src/edit/tests/matrix.rs` and
  `crates/nle-core/src/edit/tests/clip/delete.rs` (same line count, doc budget
  unchanged at 31 docs/4,682 lines), pinned by maintenance contract test
  `test_transitions_doc_guards_include_delete_matrix`.
- Verification observed: focused `nle-core` suites `edit::tests::rational` 6
  passed, `transitions` 19, `fade_trim` 12, `blend_trim` 12; full
  `cargo test -p nle-core --lib` 1,147 passed, 0 failed, 0 ignored;
  `scripts/tests/test_standards_maintenance_contract.py` 47 tests passed
  (including the new contract test); `cargo fmt --all --check`, default and
  headless clippy (`--locked --all-targets -- -D warnings`), rustdoc
  (`RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`), `line-budget`,
  `complexity-budget` (20 entries), `doc-budget`, `standards` (434 rules:
  408 enforced, 0 enforceable, 0 code-shape, 26 rationale),
  `standards-boundaries` self-test and live, `docs-paths` self-test and live,
  `version-check` self-test/live, `tickets.sh` self-test, `doc-budget`/
  `standards`/`complexity-budget` self-tests, `bash -n scripts/*.sh`,
  `tickets.sh check` and `git diff --check` pass.
- Quick gate (`scripts/check.sh --quick`): 5,146 passed, 0 failed, 0 ignored.
- Review follow-up (commits `f7c8abe2`, `753e6fb7`, plus this ticket note):
  - F01.1: added
    `retime_incoming_side_refuses_a_hostile_denominator_instead_of_panicking`
    with a clip↔clip fixture whose right clip reaches `retime_incoming_side`;
    verified the old raw `Ratio` subtraction panics while the checked path
    returns typed `TooLong`.
  - F02.1: `docs/pitfalls/transitions.md` now cites
    `crates/nle-core/src/edit/tests/rational.rs`; the extended
    `test_transitions_doc_guards_include_delete_matrix` asserts the citation
    and both hostile retime test symbols.
  - Review-fix verification observed: `edit::tests::rational` 7 passed,
    `test_transitions_doc_guards_include_delete_matrix` passed,
    `cargo fmt --all --check`, line/complexity/doc budgets (31 docs, 4,682
    lines), standards (434 rules), docs-paths, standards-boundaries, tickets
    check and `git diff --check` pass; quick gate (`scripts/check.sh --quick`):
    5,146 passed, 0 failed, 0 ignored.
