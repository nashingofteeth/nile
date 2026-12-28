kind: ticket
status: active
area: transitions
branch: feat/image-matte-options
parent:
blocked-by:

# Image matte channel and invert options

## Context
Image/bitmap mattes currently read only a mask image's luma channel (white
keeps, black hides). Mask assets often carry their mask in alpha (transparent
vs opaque) or need inverted polarity; users need an explicit channel choice
and invert toggle on both static and keyed image mattes, while keeping luma
non-inverted as the default.

## Acceptance
- [ ] `ImageMatteChannel` (`luma` default, `alpha`) and `invert` live on both
      `Effect::ImageMatte` and `ImageMatteParams` keys (discrete keys resolve
      all three fields together); CLI/`:effect image-matte` gain
      `--channel luma|alpha` and `--invert`; TUI key rows/forms show and edit
      them (static add/edit stays CLI-only like LUT).
- [ ] Rendering extracts the alpha plane for `alpha` (`format=rgba,
      alphaextract`), applies `negate` for `invert`, scales to the effect
      canvas and preserves prior alpha/YUV composition; keyed passes and
      transition sides carry the options; proxy/OTIO/serialization stay
      current.
- [ ] Schema bumps to project v37/history v40; `nile project migrate`
      rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36→v37 (v36 image
      mattes gain luma/non-inverted defaults) and resets pre-v40 history.
- [ ] Core parse/model/key tests, ffmpeg graph tests, CLI behaviour export
      tests (luma vs alpha mask, invert, keyed/options and invalid channel)
      cover the options; docs/standards/PLAN/history/parity/ticket current;
      full gate passes.

## Plan
- Model: add `ImageMatteChannel` in `timeline/keyframe.rs`, fields with serde
  defaults on `ImageMatteParams`/`Effect::ImageMatte`/`EffectKeyParams`,
  factory `Effect::image_matte_with`, resolved discrete resolution, details and
  validation; parse `--channel`/`--invert` through the shared `EffectArgs`
  parser and TUI key form.
- Render: `chain_impl` builds the mask chain by channel (`format=gray` vs
  `format=rgba,alphaextract`) and optionally appends `negate`; verify
  `negate` on gray output with ffmpeg and pin graph strings; proxy hash already
  hashes effect JSON plus mask path/mtime, tests confirm option changes move it.
- Schema/docs: bump PROJECT_VERSION/HISTORY_VERSION and migration/version
  prose; refresh parity snapshots; update docs/cli/README/pitfalls/standards/
  PLAN/history and close the ticket after gate/review.
