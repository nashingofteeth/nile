kind: ticket
status: done
area: tooling
branch: feat/standards-boundary-followups
parent: T-20261217-standards-as-checks
blocked-by:

# Standards boundary follow-ups

## Context

Slice 1 (`T-20261217-standards-boundary-guards`) closed with 43 remaining
`enforceable` registry rules that were inventoried for boundary/invocation
hardening but were not cheaply covered by its static guard. Keep them on an
open ticket so `scripts/standards.sh --report` does not attribute open work to
a done branch and `/audit` can triage them deliberately.

## Acceptance

- [x] Triage the 43 enforceable boundary rules; wire a deterministic guard or
  test where cheap, otherwise reclassify with a reason and cite the owning
  check.
- [x] Keep the registry free of rules parked on done tickets
  (`scripts/standards.sh` rejects that shape).
- [x] Full gate passes and any new guard has a seeded self-test.

## Plan

- Start from `./scripts/standards.sh --report` for this ticket and cluster by
  area; fold small guards into existing scripts/tests rather than adding a new
  parallel checker.

## Outcome

Triaged all 43 enforceable boundary rules: none needed reclassification; all
43 are now `enforced` (15 cite `scripts/standards-boundaries.sh`, the rest
cite existing or new tests). Registry totals: **427 rules (97 enforced, 306
enforceable, 24 rationale)**; the 306 open enforceable rules remain on
`T-20261217-standards-invariants-followups`, and truncated follow-up
statements were restored.

`scripts/standards-boundaries.sh` gained self-tested guards (seeded violation
for each in `--self-test`) for: loopback-only networking, Cargo
ownership/profile/lld flags, sampling-module purity, the ML dependency
allowlist, quiet monitor proxy/stream/stills and the `nile still` export graph,
the Rex SHM prohibition, off-thread black-filler/import probing,
lock-before-split, protocol timeout ownership, and Rex 10 s timeout plus
failed-pane tail/close/kill ordering.

Review fixes F16.1–F16.5 folded in: failed-pane cleanup ordering is scoped
to `cleanup_failed` with missing-kill and reversed-order seeds; import probing
must sit inside the spawned closure; the Rex 10 s timeout is bound to
`SPLIT_TIMEOUT` used by `split_with`; lld flags are required per Linux target;
and `Cargo.lock` must be git-tracked when the root is a checkout.

Rust coverage added/extended: sampling payload validators reject
`Ragged`/`Empty` without caching and cache hits require complete matching
metadata; the analyzer rejects a wrong sample key or metadata byte count;
protocol parsing refuses unknown methods and wrong-typed fields; Rex tests
prove first-JSON parsing returns while `--wait` stays open and that a silent
split times out and kills its client. The rex split timeout is a testable
seam (`split_with_timeout`, default 10 s).

Verification: `scripts/standards-boundaries.sh --self-test` and live check,
`scripts/standards.sh --self-test` and live check, `scripts/doc-budget.sh`,
`scripts/line-budget.sh`, `scripts/docs-paths.sh`, `scripts/version-check.sh`,
`scripts/tickets.sh check`, 29 Python contract tests, and full
`scripts/check.sh`: **4135 passed, 0 failed, 0 ignored** (3318 default + 817
headless; demo passed; project v30/history v33).
