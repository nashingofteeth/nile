kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Fix clip-expert crop feedback shift sign

## Context

On clean `main` at `04df731c`, the clip-expert test
`experts/clip/tests/feedback.rs::crop_notes_keep_each_shots_source_window`
fails deterministically:

```
cargo test --locked -p clip-expert --test feedback crop_notes_keep_each_shots_source_window
```

`feedback` + `corrections --write` produce a first crop whose `shift_x` does
not satisfy the expected `< 0.0` for the "move crop left" note on asset 1
(`experts/clip/tests/feedback.rs:278`). This blocks the full repository gate
for unrelated slices.

## Acceptance

- [ ] `cargo test --locked -p clip-expert --test feedback
      crop_notes_keep_each_shots_source_window` passes on `main`.
- [ ] The left/right crop-note sign mapping and correction serialization are
      pinned by the existing feedback test (or a clearer focused test).

## Plan

- Inspect the clip-expert feedback/corrections shift calculation and fixture
  media/clip geometry.
- Fix the sign/offset regression without weakening the crop-note contract;
  run the `clip-expert` feedback/corrections tests and then the full gate.

## Outcome
