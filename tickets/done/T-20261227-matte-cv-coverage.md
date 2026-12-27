kind: ticket
status: done
area: annotations
branch: feat/matte-cv-coverage
parent:
blocked-by:

# Matte coverage in CV checks

## Context
After the matte slices, `work_in_frame` skips a matte-only clip and
`subject_in_frame` treats the whole content box as visible: both ignore the
alpha mask because `EffectGeometry` tracks only the opaque picture box.
Image/bitmap mattes cannot be evaluated from the model (nle-core has no file
I/O), so they need an explicit unverifiable path rather than a false pass.

## Acceptance
- [x] `EffectGeometry` tracks one elliptical matte support alongside the
      opaque box, transforms it through later crop/scale/offset effects, and
      marks image mattes (or ambiguous multiple ellipses) as unmodeled.
- [x] `geometry_chain_at` resolves matte-only stacks and requires the asset
      frame size; `work_in_frame` judges the matte support bbox (intersected
      with content) against margin and fails empty support; `subject_in_frame`
      requires every projected box corner inside the ellipse inset by the
      margin while keeping existing content/fit margin rules. Keyed mattes
      resolve per frame; image-matte stacks are Unverifiable with a named
      detail.
- [x] Core geometry tests cover ellipse transforms and keyed resolution;
      expect tests cover matte-only pass/fail in `work_in_frame`, corner
      inside/outside and keyed movement in `subject_in_frame`, and image-matte
      unverifiable. Docs/standards/ticket/PLAN update; full gate passes.

## Plan
- Add `MaskState`/`EllipseMask` to `Picture` (`timeline/geometry.rs`):
  `Matte` records the same `crop_content` window center/radii/feather used by
  `geq`; `scale_content`/`offset_content` transform it with the same
  `kx/ky`/`dx/dy` as the map; crop keeps canvas coords while content clips the
  intersection. Expose `EffectGeometry::ellipse_scaled`, `has_mask`,
  `has_unmodeled_mask`; image matte sets unmodeled and a second ellipse marks
  unmodeled (no false claim).
- `expect/geometry.rs`: include Matte/ImageMatte in `has_geometry`; return the
  resolved chain so `EffectGeometry::scaled` builds the mask at the same 1×/2×
  resolution as export.
- `work_in_frame`: after geometry, return Unverifiable on unmodeled masks;
  replace visible box with `content ∩ ellipse bbox` for mattes; empty fails.
- `subject_in_frame`: `frame_geometry` fails unverifiable if unmodeled; in
  `check_subject_boxes`, map the detected box to source pixels with
  `project_scaled`, require all four corners inside `ellipse` inset by margin
  (`s = 1 - 2*margin/100`) so convex boxes stay inside; keep existing fit
  viewport margin check. Document support/core convention: support (alpha>0)
  is visible, soft feather boundary uses inclusive d<=1 conservatively.
- Tests in new `timeline/tests/matte_geometry.rs` and `expect/tests/matte.rs`;
  update `matte_alpha_is_not_folded_into_cv_geometry` and docs
  (`crop-keyframes`, `mpv-ffmpeg`, standards).
- Rust concept: keep masks inside the same pure `Picture` tracker as geometry
  so render, checks and fit mapping cannot drift; resolution stays a pure
  decide/apply split with no filesystem reads in nle-core.

## Outcome
- Branch `feat/matte-cv-coverage`, commits `571370aa` (geometry mask state,
  CV matte checks, tests, docs/standards), `2488877c` (PLAN/ticket close) and
  `e816e333` (review fix: keep AGENTS.32 statement aligned with AGENTS.md).
- `Picture` now carries a `Copy` `MaskState` with one analytic `EllipseMask`:
  `Matte` records the same `crop_content` window used by `geq`, `scale_content`
  and `offset_content` transform the ellipse with the map (`kx`/`ky`/`dx`/`dy`),
  crop clips via content intersection, and `ImageMatte` or a second ellipse
  marks the mask unmodeled. `EffectGeometry` exposes `ellipse_scaled`,
  `has_mask` and `has_unmodeled_mask`; `geometry_chain_at` resolves
  `Matte`/`ImageMatte` so matte-only clips require the asset frame size.
- Rust concept: the pure geometry tracker owns render and check geometry (no
  filesystem reads in `nle-core`), so the ffmpeg `geq` window, CV margins and
  keyed resolution cannot drift; `ImageMatte` is explicitly unmodeled instead
  of guessing pixels from a file.
- `work_in_frame` intersects content with the elliptical support bbox (fails
  empty support), `subject_in_frame` requires all four projected box corners
  inside the margin-inset ellipse while keeping content/fit margin checks, and
  both return `Unverifiable` with a named detail for image mattes or multiple
  ellipses. Keyed mattes resolve per sampled frame.
- Tests: `timeline/tests/matte_geometry.rs` pins window/scale/offset/order,
  keyed resolution and multi-ellipse unmodeled; `expect/tests/matte.rs` covers
  work pass/fail/empty/keyed, subject pass/corner-fail/keyed movement and
  unverifiable image/duplicate mattes; docs (`analysis`, `crop-keyframes`) and
  `PITFALLS.analysis.*` / `AGENTS.32` guards updated.
- Full gate: 4,821 passed, 0 failed, 0 ignored (3,847 default + 974
  headless), release build and demo pass; docs gate passes after this close.
- Residual: one analytic ellipse per clip (multiple ellipse mattes are
  unverifiable); image matte alpha coverage stays unverifiable by design.
