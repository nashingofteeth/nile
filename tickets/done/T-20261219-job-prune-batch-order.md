kind: ticket
status: done
area: tooling
branch: fix/baseline-tests
parent:
blocked-by:

# Make job-batch prune ordering test follow completion times

## Context

CI run `50526138273` on Linux failed `Test headless` in
`crates/nle-cli/tests/serve_jobs.rs::job_batch_queues_one_export_per_sequence_through_the_cli`
at line 871: the CLI printed `pruned 2 job(s) in batch …: #2 #1`, while the
test expected `#1 #2`. Local runs passed.

`prune_plan_in_batch` orders retention old→new by finish time
(`finished_at.unwrap_or(created_at)`), id tiebreak. The test cancels a running
job and a queued job; the queued cancel can finish before the running worker
observes its cancel flag, so `#2` can legitimately be older than `#1`. The
production order is documented and unit-tested; the integration assertion
hard-coded id order.

## Acceptance

- [x] `job_batch_queues_one_export_per_sequence_through_the_cli` stops
      assuming `#1 #2` submission order, parses the prune line's id list and
      asserts it is exactly `#1` and `#2` in either order, and leaves the core
      retention-order test as the ordering guard.
- [x] The test passes repeatedly in default and headless suites.

## Plan

- Relax the integration assertion so simultaneous cancels may finish in
  either order; keep the exact oldest-first order pinned by the core
  `retention_in_batch_counts_and_prunes_only_that_batch` unit test.
- Run the `serve_jobs` test repeatedly (headless too), then the full gate.

## Outcome

Implemented on `fix/baseline-tests`: the integration test parses the batch
prune line's trailing id tokens, sorts them and asserts exactly `#1` and `#2`
without assuming submission-id order, while the core retention test continues
to pin the oldest-first-by-finish-time ordering rule itself.

Review follow-up: the parsed trailing id tokens are sorted and compared as
exactly `["#1", "#2"]`, rather than independent substring checks.

Verification: the focused `serve_jobs` test passed default and headless runs;
full `CHECK_SKIP_INSTALL=1 scripts/check.sh` passes: **4,231 passed, 0 failed,
0 ignored** (3,381 default + 850 headless), release build and demo passed.
