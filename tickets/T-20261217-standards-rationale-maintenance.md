kind: ticket
status: proposed
area: docs
branch:
parent: T-20261217-standards-as-checks
blocked-by:

# Standards rationale maintenance

## Context

The standards registry keeps 18 `rationale` entries (workflow, teaching and
explanation rules that stay prose) under this ticket so the registry report
and the done-ticket guard have an open owner after Slice 4. They are the
why/what-to-teach layer behind the enforced and ticketed rules; review them
when the workflow or docs change.

## Acceptance

- [ ] When a rationale rule is superseded, update or delete its registry entry
  and owning doc text together.
- [ ] Keep `scripts/standards.sh --report` free of open rules on done tickets;
  rationale statements stay one line <=180 chars and point at existing docs.

## Plan

- Check this ticket during `/audit` S14 docs drift and whenever AGENTS/docs
  wording changes; no implementation code expected.

## Outcome
