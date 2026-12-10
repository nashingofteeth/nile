kind: ticket
status: proposed
area: analysis
branch:
parent:
blocked-by:

# Probe the media behind `verify`/`audit`

## Context
The crop-stability, duplicate, pumping and rendered-vs-source probes stay
external today. `PLAN.md` wants a decision per probe: in-tree, or documented as
external with the reason.

## Acceptance
- [ ] Each of the four probes has an owner line in
  `docs/pitfalls/analysis.md`: in-tree or external.
- [ ] Any in-tree probe has a `hostile_*` or `behaviour_*` test.
- [ ] No probe samples a keyed crop or a blend frame as if it were source.
