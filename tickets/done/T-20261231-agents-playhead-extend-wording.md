kind: ticket
status: done
area: tooling
branch: fix/agents-playhead-extend-wording
parent:
blocked-by:

# Align AGENTS playhead extend wording with TUI-only edge landing

## Context
The S12 playhead audit (`T-20261231-audit-s12-playhead`) fixed
`docs/pitfalls/playhead.md` and `PITFALLS.playhead.003` so only TUI armed
extend commits land on the edge while serve and one-shot CLI `Extend` actions
follow the shared media/source-frame anchor. Two remaining statements still
carry the unqualified "extend lands on the edge" wording:
- `AGENTS.md:119` (Playhead rules).
- `docs/standards.toml` `AGENTS.44` statement, which mirrors `AGENTS.md`.

`AGENTS.md` changes require explicit user approval, so S12 could not edit it.

## Acceptance
- [x] With user approval, `AGENTS.md:119` qualifies extend landing: TUI armed
      extend commits land on the edge; serve/one-shot `Extend` anchors by the
      shared media/source frame; undo returns to the caller's `from`.
- [x] `docs/standards.toml` `AGENTS.44` statement matches the approved
      `AGENTS.md` wording, and standards/maintenance contract checks pass.
- [x] Focused docs/ticket/standards/diff checks pass; no unrelated `AGENTS.md`
      edits.

## Plan
- Ask the user to approve the `AGENTS.md:119` wording change (keep the
  `AGENTS.md` line budget at 131; trim another line if needed rather than
  raising it).
- Update `AGENTS.44` in the same commit and extend the playhead maintenance
  contract test if useful to pin the approved wording.

## Outcome

User approved the wording change. `AGENTS.md:119` and `docs/standards.toml`
`AGENTS.44` now state TUI armed extend lands on the edge while serve/one-shot
Extend anchors by the media frame; the playhead maintenance contract test pins
both statements, and the PLAN deferral was removed. Review follow-up restored
the "offset or land on seam" clause in a <=180-char statement and cited the
serve/CLI extend guard tests in `AGENTS.44.enforced_by`. Full maintenance
contract suite passes; standards, doc/line budgets, tickets and diff pass.
