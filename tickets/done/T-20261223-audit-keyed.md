kind: ticket
status: done
area: crop-keyframes
branch: fix/audit-keyed
parent:
blocked-by:

# Audit fixes: keyed retime source frames, 2x geometry, LUT paths and crop docs

## Context

Audit pin `d74939b9` S17 keyed-effect findings:

- F01: `retime_list` maps `key.at` and `origin` independently through the same
  affine source boundary, cancelling the `asset_in` shift out of the visible
  key time `key.at - origin`; a retimed key does not stay on its source frame
  when `asset_in` moves.
- F02: keyed deliverables compile passes at 2x source canvas (`factor = 2`,
  `chain_exact` at `(cw, ch)`), while `Effect::geometry`/CV checks resolve at
  1x, so integer rounding can differ by up to half a source pixel.
- F03: `Effect::Lut` validation only checks key times; empty/whitespace-only
  base and key paths pass validation while the action path refuses them.
- F04: legacy crop-pass docs still claim `crop_window_at` and
  `window_size_pixels`/`window_start_pixels` are what the exporter/CV checks
  use; export now resolves `Effect::at` and checks use `Effect::geometry`.

## Acceptance

- [x] `retime_list` maps each key's visible local time through the source
      boundary and re-adds the newly mapped origin, preserving source frames
      when `asset_in` moves; guards cover origin 0 and 1/4 cases and existing
      retime expectations are updated.
- [x] Keyed clip geometry used by CV checks resolves on the same 2x supersampled
      canvas as the export and reports fractional source-pixel boxes/projections;
      static clips stay 1x; guard proves 321px 50% crop gives 160.5 not 161 and
      subject/work-in-frame tests remain green.
- [x] `Effect::Lut` validation refuses empty/whitespace base and key paths,
      guarded by a validation test.
- [x] Legacy crop-pass docs no longer claim export/CV use; focused tests and
      full `scripts/check.sh` pass; review clean.

## Plan

- Fix `retime_list` and update/add effect-stack retime tests.
- Add scaled geometry tracker helpers, select factor 2 for keyed clips in the
  CV geometry path, and route work-in-frame/subject checks through scaled
  boxes/projections; add the 2x rounding guard and update affected expectations.
- Validate LUT paths and correct crop.rs doc comments.
- Commit in logical slices, gate, review and close.

## Outcome

Completed on `fix/audit-keyed`, commits `8d36801a`, `319ba60b`, `7adf5316`, `bfa283f6`, `008766cf`:
- `retime_list` maps keyed authored coordinates/origin by the speed ratio and
  head shift, then applies one gauge shift so mapped keys stay nonnegative
  without moving visible times; guards cover source frames with moved
  `asset_in` in both directions and existing retime expectations.
- Keyed clip geometry resolves at the 2x export canvas (`EffectGeometry::scaled`,
  `expect::geometry::geometry_scale`), with fractional source-pixel boxes and
  projections; static clips stay 1x; 2x crop rounding and subject/work guards
  cover the canvas difference.
- `Effect::Lut` validation rejects empty/whitespace base and key paths; legacy
  crop-pass docs no longer claim export/CV use.
- Gate at `008766cf`: 4,569 passed (3,655 default + 914 headless), 0 failed /
  0 ignored; rustdoc, line/complexity/docs budgets, standards and release demo
  passed; local `shellcheck` unavailable. Review clean after F01.1/F02.1 fixes.

Deferred: none (S17 F01–F04 resolved).
