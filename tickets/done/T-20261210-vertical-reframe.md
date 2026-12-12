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
when a span's picture differs from the sequence aspect — the vertical case is
the example, not a special mode: 4:3 into 16:9 is a 75% height window, and a
vertical camera into a landscape show is the 31.64% height window. A
sub-pixel aspect difference (1366×768 into 1280×720) stays the whole picture,
so it does not make the clip keyed for a rounding-level crop.

The audit fix is narrower than "judge both axes": the old check compared the
percent `window.h` with `1.0`, so every production crop (h=100) was flagged as
scaled. The new check flags only a window that keeps neither axis full (a
zoom-in); a target-aspect window keeps one axis at 100%. The seat limit also
changed from `w*h/2` to `w/2`, which is the window's actual horizontal extent
and is now live for portrait deliverables. A keyed crop stays the clip's only
effect, so the CV refusal/unverifiable rule is unchanged.

`behaviour_fit::a_vertical_source_reframes_to_the_sequence_aspect` renders a
locally generated 9:16 fixture into a 16:9 sequence and checks every corner
belongs to the reframed band; it also asserts a scale cannot be stacked onto
the keyed crop. `vertical::a_vertical_source_applies_a_keyed_crop` builds and
applies the landscape plan through the catalog action path, so a planner or
apply-order regression fails. Unit tests cover the window constructor
(including the sub-pixel boundary), the generic 4:3→16:9 window, and the
audit's target-aspect case.

Residual risk: the reframe is centred and static (a head key). A
subject-aware vertical pan would need per-turn `y`/height keys in the planner
and the same CV/audit treatment; that remains a follow-up decision, not this
slice. The reframe is the generic aspect rule, so it also crops a 4:3 asset in
a 16:9 show.
