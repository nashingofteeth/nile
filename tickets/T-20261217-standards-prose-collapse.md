kind: ticket
status: active
area: tooling
branch: feat/standards-prose-collapse
parent: T-20261217-standards-as-checks
blocked-by: T-20261217-standards-boundary-guards, T-20261217-standards-invariants, T-20261217-standards-types

# Standards Slice 4: prose collapse and maintenance loop

## Context

Once Slices 1–3 turn enforceable standards into checks/tests/types, shrink
`AGENTS.md` and `docs/pitfalls/**` to workflow, rationale, examples and guard
pointers. Keep doc budgets ratcheting down and make a rule without a guard
visible to review/audit.

## Acceptance

- [ ] `AGENTS.md` shrinks toward ~half: workflow + "run this / read this" with
  each standard naming its guard/test or registry id; no rule lost without a
  guard or explicit rationale.
- [ ] `docs/pitfalls/**` trimmed to rationale/examples/war stories; restatable
  specs replaced by invariant/test/guard pointers; registry rationale entries
  reviewed and shrunk.
- [ ] Doc budgets lowered to the new counts; `scripts/doc-budget.sh` and
  `scripts/standards.sh` stay green.
- [ ] Maintenance rule documented: a new standard does not land without a
  test/guard in the same commit (or a registry entry with an explicit ticket);
  `/audit` coverage slice reads the registry report for unenforced rules.
- [ ] `docs/standards.toml` report shows only rationale/enforced or ticketed
  gaps; full gate passes.

## Plan

- Trim area by area after each guard lands, keeping docs paths/links valid and
  changing `scripts/doc-budget.txt` only downward.
- Add maintenance wording to `AGENTS.md` only with explicit user approval.
- Use `scripts/standards.sh --report` to prioritize remaining unenforced rules.

## Outcome
