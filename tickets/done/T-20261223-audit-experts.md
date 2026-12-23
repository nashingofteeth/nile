kind: ticket
status: done
area: intents
branch: fix/audit-experts
parent:
blocked-by:

# Audit fixes: expert intent provenance, events, stores and runs

## Context

Audit pin `d74939b9` S19 findings:

- F19.1: applied intent history entries and expectation annotations use the
  session history actor instead of the intent's `Actor::Agent("<name>/<version>")`.
- F19.2: `intent.apply` emits `sequence.changed` only when a sequence plan is
  present, missing a no-plan intent that switches the active sequence.
- F19.3: a corrupt `.next-id` in the intent store resets allocation to 1 and
  can overwrite an existing intent.
- F19.4: a failed clip run leaves its run record stuck at `running`;
  `RunStatus::Failed` is never produced.
- F19.5: run ids use max+1 scanning without a high-water mark or reservation,
  so deleting the newest run recycles ids and concurrent starts collide.
- F19.6: experts doc claims socket discovery and waiting on a TUI lock that
  the kit does not implement.
- F19.7: intents pitfall and CLI doc call skip transitions human-only though a
  matching policy actor may skip.
- F19.8: `ExpertContext::build` creates workspace/cases before `hello` and the
  manifest capability check, mutating the project on a refusal.

## Acceptance

- [x] Intent apply runs under the intent actor for history and expectation
      provenance, restoring the session actor afterwards.
- [x] A no-plan intent that changes the active sequence emits
      `sequence.changed`.
- [x] Corrupt or stale-low intent `.next-id` values refuse or skip existing
      ids without overwriting them.
- [x] Failed clip runs persist `failed` status.
- [x] Run ids reserve from `runs/.next-id` under a lock, never recycle deleted
      newest ids, and concurrent starts get distinct records.
- [x] Expert context docs describe real spawn/connect behavior and intent docs
      state human/policy skip rules.
- [x] Capability refusal happens before creating workspace/cases.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Fix core stores and context build order; session apply actor and serve
  sequence-changed event; expert run failure and id reservation; docs drift.
- Add guards in intent/kit/serve/clip tests; commit, gate, review and close.

## Outcome

Completed on `fix/audit-experts`, commits `2b0b17ae`, `e9bc593d`, `488a3eff`, `329fe70f`, `4ebe0605`, `b40ae915`:
- Intent apply temporarily sets the document actor to the intent's Agent
  provenance for history/expectation attribution and restores it; no-plan
  active-sequence switches emit `sequence.changed`.
- Corrupt intent `.next-id` refuses and stale-low counters skip existing ids;
  run ids reserve via symlink-safe `runs/.next-id`/`.lock` paths, never recycle
  deleted ids, and escape-safe locking gives concurrent starts distinct records.
- `ExpertContext` validates hello/capability before creating workspace/cases;
  failed clip runs persist `failed`; docs describe real spawn/connect behavior,
  run-id reservation and policy-gated skip rules.
- Gate at `b40ae915`: 4,600 passed (3,673 default + 927 headless), 0 failed /
  0 ignored; rustdoc, budgets, standards, docs paths and release demo passed;
  local `shellcheck` unavailable. Review clean after F01.1/F02.1/F03.1 fixes.

Deferred: none (S19 F19.1–F19.8 resolved).
