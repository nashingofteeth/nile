kind: ticket
status: proposed
area: intents
branch:
parent:
blocked-by:

# Unblock batch `assemble` behind the intent base-revision CAS

## Context
`PLAN.md` keeps batch `assemble` behind the intent base-revision CAS: a batch
must not accept a stale intent base. The deliver, re-propose and re-approve
loop is the gate; the model is in `docs/pitfalls/intents.md` and the kit owns
the drafts.

## Acceptance
- [ ] `assemble` refuses a batch whose base revision is not the sequence's
  current revision, with a typed error naming the intent.
- [ ] A `behaviour_*` test walks deliver → stale base refused → re-propose →
  re-approve → assemble.
- [ ] `PLAN.md` "Next up" drops the blocker note when the slice lands.
