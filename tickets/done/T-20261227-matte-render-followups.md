kind: ticket
status: done
area: transitions
branch: feat/matte-render-followups
parent:
blocked-by:

# Matte render follow-ups

## Context
The matte slice landed a soft elliptical alpha mask rendered with ffmpeg
`geq`, but left two renderer follow-ups: no dedicated behavior test proving a
transition side carries the neighbor's matte, and the `geq` chain evaluates
all four planes with `pow(...)` so large frames are slower than necessary.

## Acceptance
- [ ] A behavior test renders a transition side whose neighbor carries a matte
      and proves the matte alpha reaches the exported pixels (including the
      black/lower-track reveal), not just the static clip chain.
- [ ] The matte filter preserves YUV planes via `geq=lum/cb/cr/a` and avoids
      `pow(...)`; hard-feather compares squared distance without a square root,
      soft-feather keeps the linear edge formula. Core and graph tests pin the
      emitted filter and a behavior test checks sharp/soft pixels.
- [ ] Full gate passes and docs/standards remain current.

## Plan
- Update `Effect::apply`'s matte arm in `crates/nle-core/src/timeline/effects/apply.rs`
  to emit `geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='...'`, precompute
  `rx^2`/`ry^2`, use `(X-cx)*(X-cx)` and `(Y-cy)*(Y-cy)`, and compare squared
  distance for `feather == 0`. Soft feather still uses `sqrt` because the edge
  is linear in normalized radius.
- Add a transition-side matte test in `crates/nle-cli/tests/behaviour_mattes.rs`
  (or the graph battery) and update `docs/pitfalls/crop-keyframes.md` /
  `docs/pitfalls/mpv-ffmpeg.md` if wording changes.
- Rust concept: keep the filter compiler pure in `Effect::apply`; tests pin
  both the generated string and rendered pixels so the reordered YUV expression
  can't drift from alpha behavior.

## Outcome
- Branch `feat/matte-render-followups`, commits `25620861` (matte filter
  fast path, transition/graph tests, docs) plus this close.
- Elliptical matte now emits `geq=lum/cb/cr/a`, preserving YUV planes and
  computing only alpha; mixed pixel math replaces `pow()` and hard feather
  compares squared distance without `sqrt` (soft feather keeps the linear
  radius edge). Core chain assertions pin the emitted filter; graph test
  counts the matte chain on a clip and its transition side.
- `behaviour_mattes` adds a transition-side render test: a dissolve side
  carrying the neighbor's matte still reveals the lower base at the corner
  while keeping the top clip at the centre.
- Full gate: 4,788 passed, 0 failed, 0 ignored (3,822 default + 966
  headless), release build and demo pass.
