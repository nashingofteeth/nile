kind: ticket
status: done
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

- [x] `nle-core::atem` parses cumulative `upstreamKeys` updates into on-air
  DVE overlay spans with transform samples (start/end/samples; fill-source
  split; non-DVE keys exposed too).
- [x] `nile import-atem` adds one overlay video track per DVE keyer: clips
  on the fill-source camera with keyed nile `Offset`+`Scale` effects matching
  ATEM scale/position (Amaranth 24 fps, 1920×1080), gaps between spans.
- [x] `nile export-otio --bake-effects FILE` renders every effect-bearing
  video span through the export graph into `.<stem>.otio-media/` and adds
  opaque baked clips on a top track, leaving original cuts beneath and
  clearing the baked effects from the export clone (no lossy warnings for
  baked effects; `--strict` accepts); stdout `-` refuses.
- [x] Amaranth project updated via nile commands (DVE overlay + MIC 1 audio,
  preserving trim edits) and paged Resolve OTIO re-exported with baked effects.
- [x] Docs/tests updated; `scripts/check.sh` green on the branch.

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

Landed on `feat/atem-dve` in commits `cc8b32a1` (ATEM DVE parser), `d19e0da2`
(cli overlay import), `652369e8` (`--bake-effects`), `cd462e7b` (docs),
`e19b1ad5` (budget/flag fixes) and `9a496305` (review fixes), plus the
ticket-closing commit.

- `nle-core::atem` folds `upstreamKeys` partial updates into on-air
  `DveOverlay` spans with frame-precise samples, filling-source splits,
  same-frame replacement, post-session clamping and open-tail flags.
- `nile import-atem` adds one overlay video track per DVE keyer: clips on the
  fill-source camera with `Offset` then `Scale` effects. Mapping: ATEM size
  ×100, position ×100/32 frame widths, y up→down and aspect-scaled, pre-scaled
  offset `2p/(1+S)` for the exact affine zoom/pan; ATEM state holds between
  change frames and steps on the change frame. Non-DVE keys warn once and skip.
- `nile export-otio --bake-effects FILE` preflights strict/lossy refusals,
  widens effect spans around straddling transitions, renders each composite
  span with input-seeking into a temp directory, probes renders into the
  export clone, clears baked effects, inserts an opaque top video track above
  every video track (even with audio interspersed) and publishes media
  atomically to `.<stem>.otio-media/`; failures sweep temp media and re-bakes
  sweep stale spans. `-` stdout refuses because media needs a directory.
- Amaranth project updated via nile commands (import-atem --force with MIC 1,
  delete leading gap, trim-in clip 1 at 13/24 --ripple, delete trailing gap):
  `V1` 146 program clips, `V2` 112 overlay segments / 56 keyed effect clips,
  `A1` 1 MIC clip; duration 75264 frames. `export-otio --bake-effects --strict`
  wrote `261123_Amaranth.otio` (+ `_tc.otio`) with 4 tracks / 259 clips,
  `V3` 56 baked clips totalling 31985 frames (1332.7 s) and 2.4 GiB of
  `.261123_Amaranth.otio-media/span-*.mp4`, 0 warnings.
- Verification: `CHECK_SKIP_INSTALL=1 CARGO_BUILD_JOBS=4 RUST_TEST_THREADS=4
  nice -n 10 scripts/check.sh` on `9a496305`: `tests (default): 3330 passed`,
  `tests (headless): 824 passed`, `test totals: 4154 passed, 0 failed,
  0 ignored`, plus fmt, clippy, docs, budgets, standards, release build and
  demo. Review findings F16.1–F16.6 and F16.8 fixed with regression tests;
  F16.7 handled with frame-step hold keys and geometry test.
- Backups: `/tmp/amaranth_nile_pre_stepkeys_20261217-233408.json`,
  `/tmp/amaranth_history_pre_stepkeys_20261217-233408.json` (and earlier
  pre-audio/pre-DVE backups).
- Residual risk: Resolve import of the baked V3 top track is manual (not in
  CI); baked H.264 spans are intermediate media (2.4 GiB), while V1/V2 cuts
  remain editable beneath; non-DVE (Luma/Chroma/Pattern) active keys are
  warned and skipped; ATEM state between records follows frame-step holds.
