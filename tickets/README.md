# Work items

One Markdown file per **todo**, **ticket** or **plan**. `PLAN.md` is the
roadmap and links these; it is not a second backlog. `docs/history.md` is the
landed record. The gate and the listing live in `scripts/tickets.sh`.

## File, claim, plan, close

1. **File.** `scripts/tickets.sh new todo try-shellcheck` (or `ticket`, `plan`)
   writes `T-YYYYMMDD-try-shellcheck.md` from `_template.md`. Fill
   `## Context`; a `ticket` needs `## Acceptance` with the test or argv that
   proves it, and a `plan` needs `## Plan`.
2. **Claim.** Before dispatching parallel work, set `status: active` and
   `branch: feat/<slice>` in an intake commit on `main` (only `tickets/`
   paths may commit on `main`), so every agent sees the claim on `main`. The
   feature branch edits only its own ticket; `PLAN.md` and `docs/history.md`
   stay with the integrator after the batch.
3. **Plan.** Put options, the chosen shape and the Rust concept to teach in
   `## Plan`, not in the session.
4. **Close.** Fill `## Outcome` (commit range, deviations, residual risk), set
   `status: done`, then `git mv tickets/<id>.md tickets/done/` in the branch's
   final commit. Abandoned work is `status: dropped` with the reason in
   `## Outcome`. The merge subject repeats the id.

A one-commit fix does not need a ticket. File one when the work outlives the
branch, needs a plan, or must be visible to the next agent.

## Header

The block before the `# <title>` heading is `key: value`, one per line. A
whitespace-preceded `#` starts an inline comment; unknown or duplicate keys are
errors.

| Key | Value |
|---|---|
| `kind` | `todo` (unscoped), `ticket` (has acceptance), `plan` (parents tickets) |
| `status` | `proposed`, `active`, `blocked`, `review`, `done`, `dropped` |
| `area` | a `docs/pitfalls/<area>.md` stem, or `tooling`/`docs` |
| `branch` | required for `active`/`review`; the worktree branch owns the ticket |
| `parent` | optional ticket id of the plan this serves |
| `blocked-by` | optional ticket ids; every id must resolve |

`done` and `dropped` live in `tickets/done/`; every other status lives in
`tickets/`. Filenames are ids (`T-YYYYMMDD-slug`): date-based, so two branches
never race a counter.

## Gate

`scripts/tickets.sh check` runs in `scripts/check.sh`, both `check.yml` jobs
and `docs.yml`: names, header keys and enums, required sections, `done/`
placement, resolved `parent`/`blocked-by`, and every `T-...` reference in
`PLAN.md`, `AGENTS.md`, `README.md` and `docs/**`. A `ticket` needs a non-empty
`- [ ]`/`- [x]` item under `## Acceptance`; a `plan` needs non-empty `## Plan`
text; and a `done`/`dropped` ticket needs non-empty `## Outcome` text.
`active`/`review` tickets need a `branch:` shaped `feat/<slug>` or
`fix/<slug>`, and two of them cannot claim the same branch. In a `feat/` or
`fix/` checkout the checked-out branch must be claimed by an active/review
ticket or a done/dropped ticket (proposed/blocked headers do not claim a
working branch); integration/main checkouts (including detached HEAD) are
exempt so the claim-only intake commit on `main` stays valid.
`tickets.sh list [--open|--active|--area <area>]` prints the open items.

Ticket bodies are exempt from `docs-paths.sh`, like `PLAN.md`: a planned path
may legitimately not exist yet. `tickets/README.md` is scanned.
