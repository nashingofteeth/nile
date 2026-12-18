kind: ticket
status: active
area: atem
branch: feat/atem-dve
parent:
blocked-by:

# Carry ATEM DVE scale/offset through nile and into Resolve

## Context

The Amaranth ATEM switcher log records an upstream-key DVE key (`keyType:
DVE`, `fillSource` 2, `isFlyKey`, `xSizePercent`/`ySizePercent` 1.5–1.84,
`xPosPercent` -12.7–0, `yPosPercent` -3.1–4.7, 56 on-air intervals). The
importer ignored `upstreamKeys`, so nile and Resolve lost the live zoom/pan.
Even when nile has `Scale`/`Offset` effects, OTIO export reports them as
lossy and Resolve cannot import them from OTIO.

## Acceptance

- [ ] `nle-core::atem` parses cumulative `upstreamKeys` updates into on-air
  DVE overlay spans with transform samples (start/end/samples; fill-source
  split; non-DVE keys exposed too).
- [ ] `nile import-atem` adds one overlay video track per DVE keyer: clips
  on the fill-source camera with keyed nile `Offset`+`Scale` effects matching
  ATEM scale/position (Amaranth 24 fps, 1920×1080), gaps between spans.
- [ ] `nile export-otio --bake-effects FILE` renders every effect-bearing
  video span through the export graph into `.<stem>.otio-media/` and adds
  opaque baked clips on a top track, leaving original cuts beneath and
  clearing the baked effects from the export clone (no lossy warnings for
  baked effects; `--strict` accepts); stdout `-` refuses.
- [ ] Amaranth project updated via nile commands (DVE overlay + MIC 1 audio,
  preserving trim edits) and paged Resolve OTIO re-exported with baked effects.
- [ ] Docs/tests updated; `scripts/check.sh` green on the branch.

## Plan

Core: extend `atem.rs` `MixEffect`/`Session`, add `atem/dve.rs` state fold and
tests. Importer: `import/atem/dve.rs` resolves fill-source cameras, maps ATEM
transform to `Offset`+`Scale` keyframes (`100/32` position scale, y-up inverted,
aspect-aware, pre-scaled offset `2p/(1+S)` for exact affine geometry), adds
video tracks before audio. CLI: `--bake-effects` slices each effect span with
`proxy::slice_tracks`, renders the composite via `export_quiet` (H.264 CRF 18
fast), probes each render into a clone, clears effects, inserts baked top track.
Ticket closes after review.

Rust concepts: cumulative partial JSON updates folded into typed state; a
pure scale/offset rewrite (affine equivalence) instead of a new effect kind;
decide/apply split keeps slice/render decisions testable; a derived export
project keeps the core OTIO serializer pure.

## Outcome
