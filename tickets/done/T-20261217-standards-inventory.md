kind: ticket
status: done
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

- [x] `docs/standards.toml` (or the chosen checked registry) lists every
  imperative rule from `AGENTS.md` bullets and `docs/pitfalls/*.md` with a
  stable id, one-line statement, classification (`enforced`, `enforceable`,
  `code-shape`, `rationale`), `enforced_by` where applicable, and `doc`
  pointer; every `AGENTS.md` bullet is covered and every `enforced_by` names
  an existing script/test/ticket.
- [x] A self-tested guard script wired into `scripts/check.sh` validates the
  registry (schema, ids, referenced checks exist, docs exist) and reports
  unenforced rules; it fails on a seeded bad entry in its self-test.
- [x] Doc budgets with a shrink-only ratchet are enforced in `scripts/check.sh`
  for `README.md`, `PLAN.md` and `docs/**/*.md` (current counts as ceilings);
  `AGENTS.md` keeps its existing raw-line ceiling in `scripts/line-budget.txt`.
- [x] Child tickets are filed for the remaining slices/clusters (Slices 1–4)
  covering unenforced rules, with the plan updated to point to them.
- [x] Docs updated (`docs/`, `PLAN.md` pointers as needed), full gate passes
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

Landed on `feat/standards-as-checks` in `a1f6dfc1` (claim + Slice 1–4 child
tickets), `a9d2f4b6` (registry + guards + CI/PLAN wiring), plus `922e4ae6`
(S16 review fixes).

- `docs/standards.toml` holds 425 rules: 32 enforced (cite existing
  script/test paths), 366 enforceable, 3 code-shape and 24 rationale (cite
  Slice 1–4 child tickets). Every list item in `AGENTS.md` and
  `docs/pitfalls/*.md` — bullets, nested bullets and numbered steps — is
  covered exactly once; 15 AGENTS paragraph rules point at heading anchors.
- `scripts/standards.sh` validates TOML schema/version, ids, one-line
  statements, heading/bullet anchors, script/test `enforced_by` targets
  (script paths under `scripts/*.sh|py`; Rust test paths with test markers),
  existing ticket ids and full list-item coverage; `--report` groups the 387
  unenforced rules by child ticket for `/audit`. Self-test covers seeded
  failures for missing refs, non-test targets, dangling tickets, uncovered
  nested/numbered items, duplicates, invalid kinds, bare/missing/duplicate
  pointers and missing Python 3.11 `tomllib` (clear refusal).
- `scripts/doc-budget.sh` enforces shrink-only ceilings in
  `scripts/doc-budget.txt` for 30 docs (README, PLAN, docs/**/*.md, 7557
  lines total); `--update` lowers ceilings, appends new docs at current count,
  and refuses growth. `AGENTS.md` stays owned by `scripts/line-budget.txt`
  (249-line ceiling) to avoid duplicate budgets. Both guards are wired into
  `scripts/check.sh`, both CI workflows and `scripts/shellcheck-targets`.
- Child tickets filed: `T-20261217-standards-boundary-guards`,
  `T-20261217-standards-invariants`, `T-20261217-standards-types` (includes
  shared session boundary) and `T-20261217-standards-prose-collapse`; plan
  `T-20261217-standards-as-checks` updated with slice links/decisions, PLAN.md
  pointer refreshed within its 205-line budget.
- S16 review fixes (`922e4ae6`): nested/numbered item extraction,
  anchored doc pointers (no bare path), strict `enforced_by` validation,
  refined code-shape classification (3 meaningful AGENTS entries), Python
  >=3.11 probe/self-test, AGENTS budget single-owner, and inventory state
  aligned with plan wording.
- Verification: `PATH=/opt/homebrew/opt/ffmpeg-full/bin:$PATH
  CHECK_SKIP_INSTALL=1 ./scripts/check.sh` on the branch: 4040 passed, 0
  failed, 0 ignored (3245 default + 795 headless), plus fmt, clippy, line/
  doc/complexity budgets, standards registry/self-test, docs paths, parity,
  shellcheck and demo.
- Residual: enforcement of the 366 enforceable/3 code-shape/24 rationale
  rules is the work of Slices 1–4; `/audit` consumption of
  `scripts/standards.sh --report` is in Slice 4; Python >=3.11 is now a
  documented gate requirement for the standards registry.
