kind: ticket
status: done
area: render-report
branch: feat/job-batch-grouping
parent:
blocked-by:

# Group and label job batches

## Context

`nile job batch` is a client-side loop of `job.submit`: jobs are independent, a
mid-batch failure names the queued jobs and leaves them, and there is no batch
id or label to list, cancel or prune as a unit. The note calls the batch
independent/non-atomic today.

## Acceptance

- [x] A batch id/group is recorded, listed and named by cancel/prune; a partial
  failure reports against it.

## Plan

- Add a validated `BatchId` newtype (1–64 ASCII letters, digits, `.`, `_`, `-`)
  in `nle-core::jobs`; `JobRecord.batch: Option<BatchId>` is optional and
  omitted when absent. Bump `JOB_VERSION` to 2 because the record shape grew.
- Carry the optional batch on `job.submit` and `job.prune` wire params (skipped
  when absent so existing requests stay byte-identical); extend the existing
  typed `Client::submit_job`/`prune_jobs` with the optional batch (the client
  crate's `pub` cap does not allow duplicate `*_in_batch` public wrappers) and
  update callers.
- `nile job batch` assigns one batch id to every submit (default generated per
  invocation, or `--batch ID`), reports it in queued lines, and names it in
  mid-batch failure errors. `job submit --batch ID` can add a standalone job to
  a group. `job ls [--batch ID]` filters and prints `batch ID`; `job cancel`
  takes a required id or `--batch ID` and cancels the group's non-terminal jobs
  (tolerating jobs that finish/finish-publishing during the pass);
  `job prune --batch ID --keep N` keeps/prunes within that group and names it
  in removed/failed output.
- Pin the record/wire/store/queue/CLI contracts (including batch-scoped partial
  failures and a finished-before-cancel job) in unit, fake-socket and
  real-server tests, update `docs/cli.md`, `docs/pitfalls/protocol.md`,
  `docs/clipgen-port.md`, and re-capture the CLI parity snapshots.

## Outcome

Implemented on `feat/job-batch-grouping` (`7c7bc291..5fa9b06c`, close commit
follows). Added `BatchId` (`crates/nle-core/src/jobs/mod.rs`), validated the
same way by `parse`/`FromStr`/serde, and `JobRecord.batch` with job schema
`JOB_VERSION = 2` (old v1 records reject and tell the caller to delete the job
directory). `JobStore::create_in_batch` records the optional batch; `prune_plan_in_batch`
filters retention to a group and counts `keep` within it.

Protocol `job.submit`/`job.prune` carry optional `batch` (omitted when absent,
so old requests stay byte-identical) and reject malformed ids as
`INVALID_PARAMS`; `Client::submit_job`/`prune_jobs` take the optional batch
directly (deviation from the early plan to keep old wrappers: adding two public
methods exceeded `scripts/complexity-budget.txt`'s client `pub` cap). The server
queue and `ServeHandler` route the batch through submit/prune; `job_call` keeps
the handler's main dispatch within its complexity limit.

CLI: `job batch` stamps one generated (`batch-<millis>-<pid>`) or `--batch ID`
id on every submit and names it in each queued line, summary and mid-batch
failure; `job submit --batch` records a group; `job ls [--batch]` filters and
prints `batch <id>`; `job cancel <ID> | --batch ID` requires a target at clap
parse time and cancels a group while tolerating jobs that already finished or
are in the worker finishing window; `job prune --keep N [--batch ID]` scopes
retention and names removed/failed jobs; TUI rows show `[batch ID]`.

Review findings F20.1–F20.5 fixed in `5fa9b06c`: tolerate finished/finishing
jobs during batch cancel with fake-socket coverage; record the typed-client
signature deviation in this ticket; require cancel target at clap parse time
with a grammar test; correct the protocol doc wording; add failure-branch and
queue batch-scope tests. Docs `docs/cli.md`, `docs/pitfalls/protocol.md`,
`docs/clipgen-port.md` (job record v2) and CLI parity snapshots updated.

Verification: full `scripts/check.sh`: **4220 passed, 0 failed, 0 ignored**
(3375 default + 845 headless; demo passed; project v30/history v33); standards
427 rules (401 enforced/26 rationale), doc budget 30 docs/4594 lines, tickets
16 open/1 active/74 done/1 dropped at the gate.
