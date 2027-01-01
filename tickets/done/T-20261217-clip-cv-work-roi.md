kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-cv-work-roi
parent:
blocked-by:

# Detect pale work material as a crop ROI separate from hands

## Context

On the Star Magnolia clips, the warm/skin `material` centroid mostly tracked
hands, so crops aimed at the hand rather than the white petal or workpiece
being handled (`#17`, `#23`, `#24`, `#41`).  The sidecar's `vivid` mask only
caught saturated objects; white petals and pale material were invisible to
the crop planner.  Add a neutral-pale work region to the CV rows and prefer
it over hand centroids when framing work.

## Acceptance

- [x] `python3 -m unittest discover -s python/ml -p 'test_*.py'` covers pale
  region detection/centroid alongside the existing warm/vivid masks.
- [x] `cargo test -p clip-expert plan::crop_plan_camera` covers a pale work
  object outranking hand material and falling back when absent.
- [x] Existing warm/vivid-only crop camera tests stay green.

## Plan

1. In `visual_cv.py`, collect bright neutral pixels (excluding warm skin) in
   `work_regions`, return a `pale` centroid+frac; emit `pale` on each row.
2. Add `pale: Option<Point>` to `frames::Frame` (serde default).
3. In `crop_plan::motion_keys_for`, read pale work points above a visibility
   floor and prefer them over hands for work framing; keep existing
   subject/lock/vivid/motion fallbacks.
4. Update `docs/experts/clip.md` and close the ticket after the full gate.

## Outcome

`af60cc8f` `feat(clip): track pale work material as a crop ROI`

- `visual_cv.py` adds `pale` to `work_regions`: bright neutral pixels
  (max > 150, min > 120, spread < 45) outside the warm-skin mask, returned as
  a normalized centroid with area fraction and emitted on every CV row.
- `frames::Frame` carries `pale`; `motion_keys_for` prefers pale work points
  covering >= 0.6% of the frame over hand material (close-up, wide, and as a
  motion-target fallback), ignoring tiny specks.
- Sidecar and Rust camera tests cover the pale centroid, pale-over-hands and
  speck fallback; docs updated.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,967 passed, 0 failed**
(3,183 default / 784 headless); Python sidecar **17 tests OK**; clippy,
rustdoc, budgets, docs paths, version and ticket gates green.
Residual: `pale` is a heuristic colour ROI (white paper/petals can include
pale tools); existing Star Magnolia CV JSON needs a fresh `clipgen cv` run to
emit `pale` for future re-plans.
