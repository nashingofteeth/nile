kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-crop-path
parent:
blocked-by:

# Constrain work-camera crop pans with a safe zone and reversal hold

## Context

Star Magnolia review notes repeatedly flagged the work cameras chasing hands
and oscillating (`#25`, `#26`, `#39`, `#40`): a small centroid drift could
trigger a pan, and a quick reversal triggered another pan back.  The default
work-camera planner centers the crop on every settled target.  Keep a
subject inside a safe band of the current window without panning, and require
a reversing move to persist much longer before it fires, while still allowing
a sustained move or reversal to reach the subject.

## Acceptance

- [x] `cargo test -p clip-expert plan::crop_plan_camera` covers: sustained drift
  inside the safe zone keeps one static key; sustained movement outside it
  still follows; short oscillations produce no extra moves; a sustained
  reversal across the hold still lands on the new side.
- [x] Existing work-camera crop tests stay green.

## Plan

1. In `motion_keys_for`, hold while the smoothed subject remains inside the
   middle half of the current crop window (`WORK_SAFE_MARGIN`).
2. Track the last move direction; a reversal within `WORK_REVERSE_HOLD` needs
   `WORK_REVERSE_SETTLE` persistence instead of `WORK_SETTLE`.
3. Add synthetic regression tests and update `docs/experts/clip.md` with the
   safe-zone/reversal rules; document the Rust concept (hysteresis/state
   machine) in the ticket outcome.

## Outcome

`f252c5f9` `feat(clip): constrain work-camera crop paths`

- New `plan::crop_path::work_path_keys` is a small state machine over
  smoothed samples: it holds while the subject stays inside the middle 50% of
  the current crop (`WORK_SAFE_MARGIN = 0.25`), absorbs sub-4% drift, needs
  0.6 s persistence normally and 2 s persistence for a reversal of the last
  move direction, keeps moves >=1.2 s apart, and ramps over 0.75 s.
- `motion_keys_for` keeps signal selection/filtering and delegates keys to
  the optimizer; synthetic camera tests cover in-band drift, sustained moves,
  2 s oscillations, sustained reversals, and all pre-existing cases.
- `docs/experts/clip.md` documents the safe band and reversal settle.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,969 passed, 0 failed**
(3,185 default / 784 headless); clippy, rustdoc, line/complexity budgets,
docs paths, version and ticket gates green.
Residual: hand-following from a genuinely large centroid jump still pans (the
optimizer suppresses drift/oscillation, not a sustained wrong target); richer
CV ROI/action tracking and an angle post-pass remain the next refinements.
