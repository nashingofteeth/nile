kind: ticket
status: active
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

- [ ] A batch id/group is recorded, listed and named by cancel/prune; a partial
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
