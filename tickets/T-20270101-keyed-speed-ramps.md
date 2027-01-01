kind: ticket
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Keyed speed ramps

## Context
Clip speed is a single rational rate crossed by `source_time` /
`offset_of_source`; retimes ripple/proxy non-1× clips and reconcile linked
audio/transition gaps (`docs/pitfalls/sequences.md`). Every effect kind already
carries optional keyframes with easing, so the remaining large model gap is a
time-varying speed curve. This is not a one-commit feature: it touches source
mapping, trims, splits, proxies, export retiming (`setpts`/`atempo`), and
interchange (`LinearTimeWarp` in OTIO).

## Acceptance
- [ ] A speed curve is representable per clip (keyed rates with linear/eased
      interpolation, checked rationals, exact at key times), with `source_time`
      mapping piecewise and clamped to the media span; `Project::invariants`
      and `Document::save` refuse invalid curves (out-of-range, non-monotonic
      source, zero/negative rate).
- [ ] Actions add/edit/delete speed keyframes (at least `:speed --at T
      PERCENT`, plus the effects-panel-style key editor or an explicit key
      form), undoable with the existing one-entry-per-edit rules and playhead
      anchoring.
- [ ] Split/trim/retime/reverse-free behavior is exact and documented:
      splitting at a key boundary redistributes keys; trimming reclamps keys;
      ripple length equals the curve integral. Linked clips and linked
      audio/transition reconciliation either derive exact spans or refuse with
      a typed error before mutation.
- [ ] Proxy cache and export graph render the curve (segment-wise retime or
      equivalent filter) with frame-exact checks on constant-rate curves
      matching today's byte-identical output; audio follows with atempo
      chained per span where feasible or is documented as refused for ramps.
- [ ] OTIO export emits a typed lossy warning (or a standard time-remap
      mapping if supported) for curves; `--strict` refuses lossy.
- [ ] Tests: `nle-core` checked-rational mapping/invariant/action tests,
      `behaviour_export*` frame checks, proxy-key tests, hostile curve tests,
      `docs/pitfalls/sequences.md` + `docs/pitfalls/atem.md` notes updated;
      version + migrate bump.

## Plan
- Start with a design note/ticket slice: decide curve model (sparse keys vs
  sampled) and audio policy before touching the export graph.
- Implement core mapping + invariants first, then actions, then proxy/export,
  then interchange. Keep constant 1×/single-rate clips on the existing path
  so byte-identical output tests stay green.
- Rust concept to teach: splitting a single enum field into a validated
  piecewise function newtype, and why the decide/apply split lets mapping
  tests run without ffmpeg.

## Outcome
