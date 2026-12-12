kind: ticket
status: active        # proposed | active | blocked | review | done | dropped
area: analysis
branch: fix/external-media-probes               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Probe the media behind `verify`/`audit`

## Context
The crop-stability, duplicate, pumping and rendered-vs-source probes stay
external today. Decide each one: in-tree, or documented as external with the
reason.

## Acceptance
- [ ] Each of the four probes has an owner line in
  `docs/pitfalls/analysis.md`: in-tree or external.
- [ ] Any in-tree probe has a `hostile_*` or `behaviour_*` test.
- [ ] No probe samples a keyed crop or a blend frame as if it were source.
