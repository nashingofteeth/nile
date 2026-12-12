kind: ticket
status: active        # proposed | active | blocked | review | done | dropped
area: crop-keyframes
branch: feat/vertical-reframe               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Port vertical reframing

## Context
The crop is still full-height: a vertical source cannot reach a landscape
target through the crop/scale path. `PLAN.md` still records the crop as
full-height; the key model is `docs/pitfalls/crop-keyframes.md`.

## Acceptance
- [ ] A vertical source reframes to the sequence aspect through the existing
  crop/scale path, with a `behaviour_*` test on a fixture clip.
- [ ] The keyed crop stays unverifiable where a key mixes with another effect
  (never sample the composite).
- [ ] `docs/pitfalls/crop-keyframes.md` states the vertical rule.
