kind: todo
status: proposed
area: render-report
branch:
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
