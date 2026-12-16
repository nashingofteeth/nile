kind: ticket
status: proposed
area: crop-keyframes
branch:
parent: T-20261215-keyed-effect-stack
blocked-by:

# Adapt clip expert crop/reframe plans to canvas-space keyed effects

## Context

`T-20261215-keyed-effect-stack` generalized keyframes to every effect kind and
made crop an ordinary canvas-space stack effect: a crop window is a percentage
window on the picture at that point in the chain (keyed or static), effects
compose in list order, and the sequence fit maps the canvas at the end. The
former keyed-crop path instead scaled/padded the window directly onto the
output ("reframe path"), so the window *was* the output picture.

The clip expert (`experts/clip`) still plans portrait 9:16 pans and the
landscape 4:3/vertical target-aspect windows as that old output-picture
reframe. Under canvas-space crop semantics those existing plans and Kumquat
deliverables render differently (padding/positioning relative to the source
canvas and the sequence fit), and the planner's assumption that a window in a
source band hidden by `cover` still fills the output is no longer true. The
packet `T-20261215-keyed-effect-stack` lands the new model, renderer and
checks; this follow-up adapts the planner, audit and existing plans before the
new semantics are treated as output-compatible.

## Acceptance
- [ ] `experts/clip` portrait/landscape crop planning and reframe helpers
  compute canvas-space windows (accounting for the sequence fit and the
  picture box at that point in the stack), including subject pans and
  target-aspect windows, without relying on the removed output-picture
  shortcut.
- [ ] Existing clip-expert plan fixtures/tests and affected Kumquat-style
  deliverables are updated or regenerated for the new semantics, with a
  checked-in before/after render or documented semantic change.
- [ ] `clipgen audit` reports canvas-space window scaling/positioning
  consistently and no longer labels target-aspect windows incorrectly.
- [ ] `docs/experts/clip.md` and `docs/pitfalls/crop-keyframes.md` describe the
  adapted planner; `subject-in-frame`/`work-in-frame` checks pass on the
  reworked fixture renders under the sequence fit.

## Plan

1. Map the old keyed-crop reframe assumption in `experts/clip` (crop planning,
   landscape alternate, subject steering, audit findings) and identify every
   place that treats the crop window as the output.
2. Choose the canvas-space crop window + fit-aware placement (or an explicit
   scale effect where the chain needs one) and update the plan compiler and
   audit.
3. Rework fixtures/tests and regenerate the affected deliverables, verifying
   with `subject-in-frame`, `work-in-frame` and `crop-stable`.
4. Update the clip expert and keyframe docs and link the outcome back here.

## Outcome

(filled when the work lands)
