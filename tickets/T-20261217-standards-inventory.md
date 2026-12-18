kind: ticket
status: active
area: tooling
branch: feat/standards-as-checks
parent: T-20261217-standards-as-checks
blocked-by:

# Standards inventory, registry and doc budgets (Slice 0)

## Context

Direction plan `T-20261217-standards-as-checks` starts with an
inventory of prose standards in `AGENTS.md` and `docs/pitfalls/**`, a checked
registry classifying each rule, doc budgets that ratchet down, and child
tickets for the enforcement gaps. The current docs are long enough that rules
drift without a red check.

## Acceptance

- [ ] `docs/standards.toml` (or the chosen checked registry) lists every
  imperative rule from `AGENTS.md` bullets and `docs/pitfalls/*.md` with a
  stable id, one-line statement, classification (`enforced`, `enforceable`,
  `code-shape`, `rationale`), `enforced_by` where applicable, and `doc`
  pointer; every `AGENTS.md` bullet is covered and every `enforced_by` names
  an existing script/test/ticket.
- [ ] A self-tested guard script wired into `scripts/check.sh` validates the
  registry (schema, ids, referenced checks exist, docs exist) and reports
  unenforced rules; it fails on a seeded bad entry in its self-test.
- [ ] Doc budgets with a shrink-only ratchet are enforced in `scripts/check.sh`
  for `README.md`, `PLAN.md` and `docs/**/*.md` (current counts as ceilings);
  `AGENTS.md` keeps its existing raw-line ceiling in `scripts/line-budget.txt`.
- [ ] Child tickets are filed for the remaining slices/clusters (Slices 1–4)
  covering unenforced rules, with the plan updated to point to them.
- [ ] Docs updated (`docs/`, `PLAN.md` pointers as needed), full gate passes
  on the branch, and the inventory avoids creating a second prose manual
  (rules stay in the owning doc; registry entries are one-liners).

## Plan

- Extract bullets from `AGENTS.md` and `docs/pitfalls/*.md`; assign ids
  (`AGENTS.<area>.<n>`, `PITFALL.<area>.<n>`); classify each and link an
  existing script/test (`scripts/check.sh`, `scripts/*.sh`,
  `crates/...` tests) or a newly filed child ticket id.
- Add `scripts/standards.sh` with `--self-test` following the existing
  guard-script pattern; validate TOML with a small Python checker (stdlib
  `tomllib`) and enforce in `scripts/check.sh`.
- Add `scripts/doc-budget.sh` with a shrink-only baseline file
  (`scripts/doc-budget.txt`) and self-test; wire into `scripts/check.sh`.
- File proposed child tickets for Slices 1–4 (boundary guards, invariant
  verifier/property tests, type refactors, prose collapse) derived from the
  inventory clusters; refresh `PLAN.md` with the new direction.

## Outcome
