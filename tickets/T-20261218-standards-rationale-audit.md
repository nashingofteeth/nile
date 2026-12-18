kind: ticket
status: active
area: tooling
branch: feat/standards-rationale-audit
parent: T-20261217-standards-as-checks
blocked-by:

# Standards rationale audit and maintenance

## Context

After the invariant follow-up triage the registry left 32 `rationale` rules:
24 owned by `T-20261217-standards-rationale-maintenance` and 8 by
`T-20261217-standards-manual-rationale`. Review those entries against the
owning docs and current tests; promote deterministically covered rules, fix
stale doc/ownership references, and close the parent standards plan once its
acceptance is satisfied. The two maintenance tickets stay open as owners for
rules that remain rationale.

## Acceptance

- [ ] Every rationale rule is reviewed against its owning doc and tests;
  rules with direct test coverage cite it as `enforced`, manual/external
  rules stay rationale on the correct open ticket.
- [ ] `scripts/standards.sh` accepts workspace expert tests as
  `test:experts/...` refs with a seeded self-test, since `cargo test` runs
  them.
- [ ] Stale rationale-doc paths are fixed (`docs/pitfalls/analysis.md` sample
  cache path).
- [ ] The parent standards plan and `PLAN.md` reflect the final counts;
  maintenance tickets carry accurate counts/ownership.
- [ ] Full gate passes with no unowned or done-ticket rules.

## Plan

- Review all 32 rationale entries; promote `intents.004`, `mpv-ffmpeg.039`,
  `sequences.034` and `render-report.013` using focused existing tests (add
  a jobs-poll throttle test), and move external duplicate-frames ownership
  (`analysis.041`) beside the other external analysis probes.
- Widen the registry's test-ref guard to `experts/` with its self-test.
- Update docs/tickets/plan and verify the full gate.

## Outcome
