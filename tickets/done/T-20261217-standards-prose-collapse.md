kind: ticket
status: done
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

- [x] `AGENTS.md` shrinks toward ~half: workflow + "run this / read this" with
  each standard naming its guard/test or registry id; no rule lost without a
  guard or explicit rationale.
- [x] `docs/pitfalls/**` trimmed to rationale/examples/war stories; restatable
  specs replaced by invariant/test/guard pointers; registry rationale entries
  reviewed and shrunk.
- [x] Doc budgets lowered to the new counts; `scripts/doc-budget.sh` and
  `scripts/standards.sh` stay green.
- [x] Maintenance rule documented: a new standard does not land without a
  test/guard in the same commit (or a registry entry with an explicit ticket);
  `/audit` coverage slice reads the registry report for unenforced rules.
- [x] `docs/standards.toml` report shows only rationale/enforced or ticketed
  gaps; full gate passes.

## Plan

- Trim area by area after each guard lands, keeping docs paths/links valid and
  changing `scripts/doc-budget.txt` only downward.
- Add maintenance wording to `AGENTS.md` only with explicit user approval.
- Use `scripts/standards.sh --report` to prioritize remaining unenforced rules.

## Outcome

Collapsed prose behind the Slice 1–3 guards, registry and types:

- `AGENTS.md`: 245 → 131 lines (near half). Keeps workflow, read-first map,
  guards/tests and registry ids (`AGENTS.*`, `PITFALLS.*`) with enforcement
  detail delegated to `docs/standards.toml`; the approved maintenance rule
  ("new standards need a guard or open-ticket registry entry") and friction
  rule are present; `scripts/line-budget.txt` lowered 249 → 131.
- `docs/pitfalls/**`: 3,274 → 301 lines (15 notes; total agent/pitfall prose
  3,519 → 432). Each note keeps its headings, rationale, war stories and
  examples; restatable specs now point at registry ids/tests/scripts.
  `docs/standards.toml` doc pointers moved from removed bullet numbers to the
  preserved heading anchors (all 425 prior rules retained, plus the new
  enforced `AGENTS.rule.maintenance` rule = 426); 24 rationale entries reviewed
  (18 shortened, 6 kept, all <=180 chars). `scripts/doc-budget.txt` lowered
  every note ceiling; total docs 7,567 → 4,594 lines. OTIO checklist war
  stories restored; stub statements `PITFALLS.analysis.035`–`039` and
  `PITFALLS.otio.013`–`016` replaced with real rules, and `scripts/standards.sh`
  now rejects numbered-list stub statements.
- Maintenance loop: `scripts/tests/test_standards_maintenance_contract.py`
  guards the new-standard wording and queue wiring; the agent-feedback
  contract test now reads the line-budget ceiling instead of hardcoding 249;
  `scripts/review/queue.md` S13 reads `./scripts/standards.sh --report` and
  requires every unenforced rule on an open ticket. `docs/review-loop.md`
  unchanged (sixteen slices).
- `PLAN.md` Open/deferred notes the landed standards batch and follow-up
  tickets. The 24 registry `rationale` entries are owned by the open
  `T-20261217-standards-rationale-maintenance` ticket (done-ticket guard).

Deviations: AGENTS update was approved by the user's "proceed" on the
proposed plan; docs were condensed aggressively because the registry now owns
restatable rules. Registry report: 425 rules (53 enforced, 348 enforceable on
open follow-up tickets, 24 rationale); no unowned rules.

Review fixes F04.1–F04.8 folded in: maintenance rule registered/guarded;
working-loop details restored in AGENTS + rationale statements; OTIO war
stories/steps restored and stub statements fixed; rationale count/max corrected;
maintenance contract test runs the registry report and checks ranges/stubs;
line-budget contract asserts exact ratchet; AGENTS id ranges skip gaps 34/38;
PLAN names the rationale-maintenance ticket.

Verification: `scripts/standards.sh`, `scripts/standards-boundaries.sh`,
`scripts/doc-budget.sh`, `scripts/docs-paths.sh`, `scripts/version-check.sh`,
`scripts/line-budget.sh`, `scripts/tickets.sh check`, 29 Python contract tests,
and full `scripts/check.sh`: **4119 passed, 0 failed, 0 ignored** (3305 default
+ 814 headless; demo passed; project v30/history v33).
