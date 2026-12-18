kind: ticket
status: active
area: tooling
branch: feat/standards-invariants
parent: T-20261217-standards-as-checks
blocked-by:

# Standards Slice 2: model invariant verifier and seeded property tests

## Context

Slice 0 inventoried scattered model and edit rules enforced only by
behaviour/hostile tests. Add one executable invariant verifier plus
deterministic model-based property tests so the rules fail in one place.

## Acceptance

- [ ] A single `Document`/`Project` invariant verifier encodes the model rules
  from `AGENTS.md` and `docs/pitfalls/**`: clips clamped to media, exact
  time/frame/speed spans, track-as-sequence contiguity, transitions sides
  contiguous at one rate, gaps/pool invariants, per-sequence playhead cursor,
  sync ripple invariants and reference integrity.
- [ ] Verifier runs in tests and on apply/save (`debug_assert` or checked
  path), and an optional `nile verify`/serve validation entry point is chosen
  and documented.
- [ ] Hand-rolled deterministic seeded edit-sequence tests (no new runtime
  dependency) over `Document`/actions assert the verifier after every op and
  undo/redo round-trip state; failure prints seed + op log.
- [ ] Coverage includes playhead anchoring/no-op, clamping, gap ripple, speed
  retime, transition trims/blends, sequence sync/overlay/audio local edits and
  range delete/lift; seeded violations fail the verifier.
- [ ] Registry entries move to `enforced` with verifier/test citations; full
  gate passes.

## Plan

- Add invariant verifier in `nle-core::document`/`project` using checked exact
  arithmetic; split decide/apply remains testable without mpv/ffmpeg.
- Add a deterministic xorshift/LCG generator and action-sequence runner under
  tests or feature-gated test support; reuse existing fixtures/actions.
- Wire into `scripts/check.sh` via normal tests; record seed/op log on failure
  and turn minimized failures into fixed regression tests.
- Update `docs/standards.toml` and trim redundant rules only after guards land.

## Outcome
