kind: ticket
status: done
area: tooling
branch: feat/clip-first-draft-framing
parent:
blocked-by:

# Improve clip-expert first-draft speaker mapping, work framing and speech cuts

## Context

Amaranth first-draft review (46 markers on the derived portrait sequences)
showed three systemic first-draft failures:

- `clipgen speakers` reported `speaker_0 -> right` at confidence 1.0 while the
  notes repeatedly flagged the centered right-seat host as the wrong speaker.
  Normative `mouth_motion` was a 30/30 tie, MAR leaned left 38/26, and the
  one-to-one branch forced the second speaker opposite even when its own lean
  was the same direction; confidence used the gap between the two leans.
  All 54.7 s of CAM1 opened on the right seat.
- Work-camera crops snapped to a single warm/hand cluster, oscillated between
  hands, started on a noisy first sample and then moved later. Review notes
  called out "hand is not the subject", wrong-direction jumps, "offset was
  good before you moved it" and "start shot with this offset" on three clips.
- CAM1 was held through silent tails (whole-span <25% speech allowed a 6 s
  span with only 33% speech), and composite moment splices produced
  CAM1-to-CAM1 jumpcuts on same-shot people in three clips.

## Acceptance

- [ ] Speaker evidence is scored per speaker and per signal (`mar` and
  `mouth_motion`), does not force an unproven second speaker opposite, and
  confidence reflects each speaker's own consistency/margin; weak or
  conflicting evidence yields `unknown`/low confidence and does not steer the
  seat. Unit and integration tests pin weak-motion + clear-MAR, same-direction
  two-speaker and Amaranth-like noisy cases.
- [ ] Work-camera crop targets a balanced work zone (equal-weight active
  hand/work clusters with vivid work; pale fallback only when no hand/vivid),
  not a single dominant hand, with a bounded safe hold, centered smoothing
  lookahead and a settled initial target; crop-path tests pin the new subject
  behavior, start stability, drift hold and oscillation suppression.
- [ ] Composite angle plans reconcile non-contiguous moment splices so the
  same camera is not held across the jump, and CAM1 spans trim/split silent
  portions to a work camera showing work while keeping speech turns. Tests pin
  both behaviors.
- [ ] Docs and plan stay current; focused tests and full gate pass; the
  first-draft Amaranth comparison uses the default judge model.

## Plan

1. Speaker map (`experts/clip/src/plan/speakers.rs`): compute per-signal,
   per-speaker turn evidence; choose the better-supported signal; assign a
   side only above a per-speaker evidence floor and never by forced
   opposition; derive confidence from the weakest assigned auto speaker.
2. Work crop (`crop_plan.rs`, `crop_path.rs`, `plan/mod.rs`): replace the
   nearest-hand/worker-lock target with a balanced work-zone target; make the
   path use centered median smoothing and hold more drift; remove the
   candidate-wide work-side lock from the crop call.
3. Angle policy (`judge/backstops.rs`, `plan/mod.rs`): split CAM1 spans at
   speech/silence boundaries and send silent pieces to visible work; reconcile
   composite splice boundaries that repeat the same camera; keep tests and
   docs in sync.
4. Validate on focused clip-expert tests, full gate, and a side-by-side
   Amaranth plan using the default model (no model override).

## Outcome

Closed on `feat/clip-first-draft-framing` (commits `5cbb7c05`, `598bf7e0`,
`c88809f8` and this close):

- `598bf7e0`: speaker map scores `mouth_motion` and `mar` per turn per speaker
  with a shared range, uses each speaker's own consistency/margin for
  confidence, no longer forces a second speaker opposite, resolves same-seat
  claims by strongest evidence, and leaves low-confidence maps non-steering;
  unsteered face spans move to visible work. Work crops target a balanced
  work zone (one vote per active hand cluster plus vivid, pale fallback only),
  use centered median lookahead with settled first keys, hold in the middle
  60% and suppress reversals longer. Face spans split at 1.5 s silences
  (ignoring <0.5 s fragments) to visible work; non-contiguous composite
  splices switch the shorter side's camera when both sides repeat a camera.
- `c88809f8`: docs updated for the new seat evidence, work-zone target and
  silent-piece/splice behavior.
- Focused `cargo test -p clip-expert`: 416 lib + all integration batteries
  passed; clippy `-p clip-expert --all-targets -D warnings` clean. Full
  `CHECK_SKIP_INSTALL=1 scripts/check.sh` exit 0 on `598bf7e0` tree:
  **4,283 passed, 0 failed** (3,427 default + 856 headless), all budgets,
  standards, boundaries and docs checks green.
- Scratch Amaranth v32 migration + default-model (`opencode-go/deepseek-v4.1-flash`,
  no model override) plan of all five clips succeeded. The new speaker map
  reports `speaker_0->right` at confidence `0.32` (below floor), so face
  spans are re-angled to work; previously right-heavy crop centers at flagged
  notes moved from 70–83% toward 44–61%. Deterministic first-draft fixture
  replay also confirmed no same-camera composite splice when both sides
  repeat.
- Not done: judge prompt/sheet-density changes and Slice 4 selection
  tightening; the live Amaranth project was not modified (still v30, scratch
  eval only). Its speaker map needs a pin if face-camera shots are wanted
  until the mouth evidence separates cleanly.
- Review hardening on the same branch: activity precedence keeps speech turns
  and visible work ahead of brightness; composite splices honor `--judge-cams`
  and scored usable cameras and also reconcile on the program-cut fallback;
  crop-path tests pin all four timings; integration tests cover same-direction
  and Amaranth-like noisy seats; docs and `PLAN.md` are current.
