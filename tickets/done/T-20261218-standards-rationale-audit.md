kind: ticket
status: done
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

- [x] Every rationale rule is reviewed against its owning doc and tests;
  rules with direct test coverage cite it as `enforced`, manual/external
  rules stay rationale on the correct open ticket.
- [x] `scripts/standards.sh` accepts workspace expert tests as
  `test:experts/...` refs with a seeded self-test, since `cargo test` runs
  them.
- [x] Stale rationale-doc paths are fixed (`docs/pitfalls/analysis.md` sample
  cache path).
- [x] The parent standards plan and `PLAN.md` reflect the final counts;
  maintenance tickets carry accurate counts/ownership.
- [x] Full gate passes with no unowned or done-ticket rules.

## Plan

- Review all 32 rationale entries; promote `intents.004`, `mpv-ffmpeg.039`,
  `sequences.034` and `render-report.013` using focused existing tests (add
  a jobs-poll throttle test), and move external duplicate-frames ownership
  (`analysis.041`) beside the other external analysis probes.
- Widen the registry's test-ref guard to `experts/` with its self-test.
- Update docs/tickets/plan and verify the full gate.

## Outcome

Audited all 32 rationale entries against their owning docs and tests. Promoted
four to `enforced` with direct test refs: `PITFALLS.intents.004`
(`intent/tests.rs`, `serve_intent.rs`, `experts/clip/tests/run.rs`),
`PITFALLS.mpv-ffmpeg.039` (core document sequence, CLI/serve sequence,
preview audio and proxy tests), `PITFALLS.sequences.034` (core document/project
sequence, CLI behaviour and serve preset tests) and `PITFALLS.render-report.013`
(lock tests plus a new jobs-poll test asserting 0/400 ms stay throttled and
501 ms refreshes). Moved external duplicate-frames ownership
(`PITFALLS.analysis.041`) from maintenance to
`T-20261217-standards-manual-rationale`, leaving that ticket at 8 and
rationale-maintenance at 20. Final registry: **427 rules (399 enforced, 0
enforceable, 0 code-shape, 28 rationale)**.

`scripts/standards.sh` now allows `test:experts/...` refs only when the path
belongs to a root `Cargo.toml` workspace member (explicit member or `prefix/*`
glob); `--self-test` covers an accepted `experts/clip` test and rejected
missing/non-member expert tests. Fixed `docs/pitfalls/analysis.md` to point
packed samples at `.nile/<project-id>/cache/analysis/` and products at
`.nile/<project-id>/analysis/products/`. Updated `PLAN.md`, ticket counts and
closed parent plan `T-20261217-standards-as-checks` as done; the two rationale
owner tickets stay open by design because the done-ticket guard requires an
open owner.

Review findings F18.1–F18.3 fixed on the branch: workspace-member validation
for expert test refs, the 400 ms intermediate throttle assertion, and the
manual rationale ticket's ownership history wording.

Verification: `scripts/standards.sh --self-test` and live check,
`scripts/standards-boundaries.sh --self-test` and live check,
`scripts/doc-budget.sh`, `scripts/docs-paths.sh`, `scripts/tickets.sh check`,
and full `scripts/check.sh`: **4185 passed, 0 failed, 0 ignored** (3353
default + 832 headless; demo passed; project v30/history v33).
