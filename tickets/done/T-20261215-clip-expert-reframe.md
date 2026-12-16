kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-expert-reframe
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
- [x] `experts/clip` portrait/landscape crop planning and reframe helpers
  compute canvas-space windows (accounting for the sequence fit and the
  picture box at that point in the stack), including subject pans and
  target-aspect windows, without relying on the removed output-picture
  shortcut.
- [x] Existing clip-expert plan fixtures/tests and affected Kumquat-style
  deliverables are updated or regenerated for the new semantics, with a
  checked-in before/after render or documented semantic change.
- [x] `clipgen audit` reports canvas-space window scaling/positioning
  consistently and no longer labels target-aspect windows incorrectly.
- [x] `docs/experts/clip.md` and `docs/pitfalls/crop-keyframes.md` describe the
  adapted planner; `subject-in-frame`/`work-in-frame` checks pass on the
  reworked fixture renders under the sequence fit.

## Plan

1. Map the old keyed-crop reframe assumption in `experts/clip` (crop planning,
   landscape alternate, subject steering, audit findings) and identify every
   place that treats the crop window as the output.
2. Chosen shape: keep `Effect::Crop` as the canonical authored canvas-space
   window (with its keys), and compile fit-aware placement as a small stack:
   - `Offset` centers the cropped picture box on the canvas (the fit viewport
     is centered); its percentage is derived from the picture box after crop.
   - `Scale` sizes that centered box to the fit's visible canvas viewport
     (`cover` = centered target-aspect viewport; `stretch` = the full source
     canvas, non-uniformly so stretch maps the target window without
     distortion). Identity placement/scale effects are omitted.
   - The derived parameters are nonlinear in the crop window, so for keyed
     crops they are keyed on the frame lattice and simplified with a
     tolerance-bounded piecewise-linear pass; keyed crop keys stay the authored
     source of truth for audit/crop-stable/provenance.
   - A landscape reframe whose inherited source fit is `contain` cannot fill
     a differing-aspect output (the fit itself pads), so the plan overrides
     that derived sequence fit to `cover` and says so.
   - Keyed `offset`/`scale` geometry is now resolved per frame by the CV
     geometry helper (it is the same static tracker after
     `Effect::resolved_stack`), and `subject-in-frame` models `cover` by
     intersecting the projected box with the fit viewport instead of returning
     unverifiable.
   Rust concept: derive layout parameters from the post-crop picture box
   instead of hard-coding an output-picture shortcut; a small pure
   decide/apply split (box math vs effect construction) keeps the planner
   testable without ffmpeg.
3. Rework fixtures/tests and regenerate the affected deliverables, verifying
   with `subject-in-frame`, `work-in-frame` and `crop-stable`.
4. Update the clip expert and keyframe docs and link the outcome back here.

## Outcome

Delivered on `feat/clip-expert-reframe` (claims/implementation `fb94335f`,
`827e09b0`, `2794ff91`; review fixes `38d89292`).

- **Planner (`experts/clip/src/plan/reframe.rs`).** The authored `Crop` stays
  the canonical canvas-space window (keys unchanged for provenance,
  `crop-stable` and audit). `stack_for_crop` derives fit-aware placement after
  it: `Offset` centers the cropped picture box (continuous percentages so 1x
  preview and 2x deliverable agree), and `Scale` sizes it to the fit viewport
  (`cover`: centered target-aspect viewport + 2 source-pixel resampling
  headroom; `stretch`: full source canvas non-uniformly so stretch maps the
  target window without distortion). Identity placement is omitted. Keyed
  derived parameters are sampled on the frame lattice (stride-capped at 5000
  samples for very long clips) and Douglas-Peucker simplified within
  `KEY_TOLERANCE = 0.005` percentage points; a negative-origin head extension
  holds the crop's static base placement. A landscape reframe over inherited
  `contain`, or `stretch` whose scale would exceed the model's 1000% cap,
  derives `cover` instead. Pixel fixtures prove a panned portrait (cover) and
  a vertical landscape (stretch) fill the frame on the 2x deliverable path.
- **Audit.** `clipgen audit` still reads the authored `Crop` window from the
  stack; target-aspect width and height windows are not labeled scaled, and
  placement effects do not change the audited source window.
- **Checks.** `geometry_chain_at` lowers every resolved effect kind through
  the static tracker, so keyed `scale`/`offset` are modeled per frame.
  `subject-in-frame` models `cover` via `report.canvas` viewport intersection
  (missing canvas is unverifiable); `work-in-frame` keeps fit projection.
  Tests cover keyed scale/offset resolution, cover intersection, a fit-aware
  cover reframe stack, and zero-margin full-bleed `work-in-frame`.
- **Docs and fixtures.** Updated `docs/experts/clip.md`,
  `docs/pitfalls/crop-keyframes.md`, `analysis.md`, `annotations.md`,
  `render-report.md`, `PLAN.md`, `docs/history.md`, and the clip skill note;
  old keyed-crop plans authored against the removed reframe path must be
  re-planned/re-rendered. Existing clip-expert tests/fixtures updated for the
  stack; integration pixel renders live in `experts/clip/tests/reframe.rs`.
- **Deferred:** `AGENTS.md` CV rule wording (keyed scale/offset are now
  modeled; only blends remain unverifiable) needs user approval; apply the
  one-line change after approval.
