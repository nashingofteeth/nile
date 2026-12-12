kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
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
- [x] A vertical source reframes to the sequence aspect through the existing
  crop/scale path, with a `behaviour_*` test on a fixture clip.
- [x] The keyed crop stays unverifiable where a key mixes with another effect
  (never sample the composite).
- [x] `docs/pitfalls/crop-keyframes.md` states the vertical rule.

## Outcome
The engine already mapped a keyed crop window onto the output, including a
height window; the gap was the clip expert's planner and audit. The landscape
alternate now emits a keyed target-aspect window (`CropWindow::for_aspect`)
when a span's picture differs from the sequence aspect, and the audit judges a
crop by both axes instead of treating any non-100% height as a scale. A
vertical source therefore keeps its full width and crops height, reaching the
landscape sequence through the existing keyed pass graph; the keyed crop stays
the clip's only effect, so the CV refusal/unverifiable rule is unchanged.

`behaviour_fit::a_vertical_source_reframes_to_the_sequence_aspect` renders a
locally generated 9:16 fixture into a 16:9 sequence and checks every corner
belongs to the reframed band; it also asserts a scale cannot be stacked onto
the keyed crop. Unit tests cover the window constructor and the landscape plan,
and the audit test pins the target-aspect window as not scaled.

Residual risk: the landscape reframe is centred and static (a head key); a
subject-aware vertical pan would need y keys in the planner, which the engine
already renders but this slice does not plan.
