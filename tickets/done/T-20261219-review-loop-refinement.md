kind: ticket
status: done
area: tooling
branch: fix/review-loop-refinement
parent:
blocked-by:

# Refine the review loop contracts

## Context

The audit/branch review setup drifted as rules moved into
`docs/standards.toml` and new subsystems landed. The audit reviewer prompt
omits the required `Friction:` line and conflates pinned audit slices with
pre-merge branch review packets; the audit command can retry a `partial`
slice indefinitely and overwrites append-only logs; stale `/review` names
point at OpenCode's built-in command instead of `/audit`/`nile-review`; the
state template's status format is not followed by the loop; and the queue
still predates text, interchange, keyed effects, experts, jobs and standards
guards.

## Acceptance

- [x] Audit and branch review have separate read-only agents/contracts:
      pinned `nile-audit-review` for `/audit` slices and `nile-review` for
      pre-merge branch review packets; both require `Friction:`, unambiguous
      `Checked clean` lists, defined severity/field rules, and exact report
      shape; read-only wording is accurate about shell verification and
      parent tree checks.
- [x] `/audit` records append-only retry suffixes, validates report shape
      before touching state, verifies worktree HEAD/clean before and after,
      attempts each incomplete slice at most once per invocation, and defines
      exact ledger/clean/friction updates in `scripts/review/state.template.md`.
- [x] Stale `/review` references are replaced with `/audit`/`nile-review`
      (including the approved `AGENTS.md` wording update) and docs describe
      both reviewer roles and the append-only retry behavior.
- [x] `scripts/review/queue.md` points at the registry and the audit reviewer
      contract, updates S01/S13 for `docs/standards.toml`, and adds coverage
      for text/drawtext, keyed effects/CV geometry, ATEM/DVE and OTIO
      interchange, experts/intents/runs, durable jobs/batches, and
      standards/boundary guards.
- [x] Contract tests guard the reviewer prompts, audit orchestration names,
      absence of stale `/review`, queue/state fields; `scripts/docs-paths.sh`
      scans `.opencode/**/*.md` with self-test coverage.
- [x] Focused tests pass. `CHECK_SKIP_INSTALL=1 scripts/check.sh` passes every
      pre-test gate plus clippy/rustdoc, then hits the pre-existing
      `clip-expert` failure `crop_notes_keep_each_shots_source_window` (also
      fails on clean `main` `04df731c`); with that one test skipped the
      default+headless suites pass (4,226 passed, 0 failed) and the release
      build passes. Docs budgets and standards registry checks pass.

## Plan

- Split `.opencode/agents/nile-review.md` (branch packet review) from new
  `.opencode/agents/nile-audit-review.md` (pinned audit slice); update
  `.opencode/commands/audit.md`, `docs/review-loop.md`, `docs/worktrees.md`
  and the approved AGENTS line.
- Make report contracts explicit: `Friction:`, repeated/bulleted `Checked
  clean`, `repro` reasoning slot, `risk` definition, no reviewer-owned
  `Next`, severity/field requirements, and `partial` slice-too-big status.
- Update queue/state/tests and docs-paths self-test; keep docs within
  budgets (condense `docs/review-loop.md`/`docs/worktrees.md` as needed).
- Verify focused Python/standards/docs-paths tests, then full gate; review
  findings fixed on this branch.

## Outcome

Implemented on `fix/review-loop-refinement` (not merged/pushed). Split the
review roles: `.opencode/agents/nile-audit-review.md` is the pinned audit-slice
reviewer spawned by `/audit`, while `.opencode/agents/nile-review.md` is the
read-only pre-merge branch reviewer for a review packet and `base..head` diff.
Both require `Friction:`, explicit `Checked clean` bullets, read-only reasoning
when no repro exists, defined `bug`/`risk`/`drift`/`nit`, at most 8 findings
with a `partial (slice too big …)` status, and no reviewer-owned `Next`.

`.opencode/commands/audit.md` now validates report shape and worktree
HEAD/cleanliness before state changes, never overwrites logs (retry suffixes
`-2`, `-3`, …), validates queue/state before writing on first run or resume,
records exact ledger/clean/friction lines without duplicating retry ids or
clean bullets, and attempts each incomplete slice at most once per invocation
(`pending` first, then un-attempted `partial`). `scripts/review/state.template.md`
defines coverage retry lists, the full `partial (...)` status vocabulary, open
ledger lines, unique verified-clean bullets and `## Friction`.
`docs/review-loop.md`, `docs/worktrees.md` and the approved `AGENTS.md` wording
name `/audit`/`nile-review` instead of `/review` and pass the branch name,
base and head SHA consistently to `nile-review`.

`scripts/review/queue.md` updates S01/S13 for `docs/standards.toml` and adds
S16–S21 for text/drawtext, keyed effects/CV geometry, ATEM/OTIO interchange,
experts/intents/runs, durable job batches, and standards/boundary guards.
`scripts/tests/test_review_loop_contract.py` guards the prompts, orchestration,
state template, docs and queue (including a stale `/review` scan across docs,
`.opencode` and the queue); `scripts/docs-paths.sh` now scans
`.opencode/**/*.md` with a stale-path self-test.

Review F01.1–F01.5 fixed on the branch: complete partial-status vocabulary in
state template; worktree HEAD/clean verification before malformed/failed
subagent return paths; queue heading validation before first-run writes; retry
ledger/clean dedupe by finding id/text; branch name/base+head inputs aligned
across branch reviewer and docs.

Verification: `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`
(39 tests, OK); `scripts/docs-paths.sh` self-test/check, `doc-budget.sh`,
`line-budget.sh`, `standards.sh`, `tickets.sh check` and `git diff --check`
pass. `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed every script/budget/
standards/docs/version/ticket/Python check, clippy (default+headless) and
rustdoc, then failed in `cargo test` on the pre-existing `clip-expert` test
`crop_notes_keep_each_shots_source_window` (assert at
`experts/clip/tests/feedback.rs:278`; the same single test fails on clean
`main` `04df731c`). With that one test skipped, default+headless suites passed
4,226 tests, 0 failed, 0 ignored, and `cargo build --locked --release` passed.
The full gate remains blocked by that baseline failure.
