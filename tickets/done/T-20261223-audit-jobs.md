kind: ticket
status: done
area: render-report
branch: fix/audit-jobs
parent:
blocked-by:

# Audit fixes: durable jobs, queue events and submit validation

## Context

Audit pin `d74939b9` S20 findings:

- F20.1: startup `sweep_temps` compares deliverable paths lexically, so an
  output aliasing another terminal job's hidden temp through `..` or a symlink
  is deleted.
- F20.2: `finish` and queued-failure paths emit `job.changed` even when
  `JobStore::update` fails, contradicting persist-before-emit.
- F20.3: `Queue::list`/`get` read the durable record before taking the queue
  lock, allowing stale non-terminal replies after terminal events.
- F20.4: `JobStore::get` deserializes the full record before the version check,
  so a newer schema with changed fields reports JSON instead of Version.
- F20.5: `JobStore::remove` deletes any numeric directory, even without
  `job.json`, instead of returning NotFound for an orphan.
- F20.6: server `job.submit` creates missing output parents before queue
  submit and leaves them behind on refusal.
- F20.7: wire `job.submit` accepts out-of-range CRF and arbitrary encoder
  presets instead of typed `-32602` validation.

## Acceptance

- [x] Sweep compares canonical output identities so aliases protect
      deliverables; `..` and symlink cases covered.
- [x] Failed job-state writes emit no unpersisted `job.changed`; queued
      failure retry leaves durable state unchanged.
- [x] `list`/`get` read under the queue lock so terminal updates are observed.
- [x] Newer schema with changed fields reports `JobError::Version`.
- [x] Removing an orphan numeric directory is `NotFound` and leaves it.
- [x] Refused server submits clean up only output parents they created.
- [x] Invalid CRF/encoder_preset are invalid params before any directory/job.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Move `output_identity` into `nle-core::jobs` and use it in sweep; version
  probe; orphan remove check.
- Reorder queue reads under lock; conditional failure events in startup;
  transactional parent dirs and export validation in serve jobs.
- Add guards; commit, gate, review and close.

## Outcome

Completed on `fix/audit-jobs`, commits `7d17d977`, `aec866d8`, `487f116e`, `c26e28eb`:
- Sweep canonicalizes output identities across `..` and symlinked parents;
  job reads probe `version` before full parse; `remove` requires `job.json`.
- Queue `list`/`get` read durable state under the queue lock, guarded by
  `get_and_list_read_durable_state_under_queue_lock` (fails old order).
- Startup queued/finish writes return before emitting `job.changed`; serve
  validates CRF/preset before creating output parents and removes only
  directories it created on refusal.
- Gate at `c26e28eb`: 4,612 passed (3,681 default + 931 headless), 0 failed /
  0 ignored; rustdoc, budgets, standards, docs paths and release demo passed;
  local `shellcheck` unavailable. Review clean after F01.1 regression guard.

Deferred: finish-persist failure leaves the durable running record until
restart recovery; TUI `:jobs` and event-bus stalled-reader behavior remain
outside this slice.
