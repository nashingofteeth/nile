kind: ticket
status: done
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
- [x] `ImageMatteChannel` (`luma` default, `alpha`) and `invert` live on both
      `Effect::ImageMatte` and `ImageMatteParams` keys (discrete keys resolve
      all three fields together); CLI/`:effect image-matte` gain
      `--channel luma|alpha` and `--invert`; TUI key rows/forms show and edit
      them (static add/edit stays CLI-only like LUT).
- [x] Rendering extracts the alpha plane for `alpha` (`format=rgba,
      alphaextract`), applies `negate` for `invert`, scales to the effect
      canvas and preserves prior alpha/YUV composition; keyed passes and
      transition sides carry the options; proxy/OTIO/serialization stay
      current.
- [x] Schema bumps to project v37/history v40; `nile project migrate`
      rewrites v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36→v37 (v36 image
      mattes gain luma/non-inverted defaults) and resets pre-v40 history.
- [x] Core parse/model/key tests, ffmpeg graph tests, CLI behaviour export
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

## Outcome
- Branch `feat/image-matte-options`, commits `149dd3b0` (model, parser,
  renderer, CLI/TUI key forms, version bump/migration, tests/docs/parity),
  `a1ebdf00` (remaining migrated-version CLI assertions), `2caa0476`
  (review fixes: ffmpeg alpha/invert graph test, transition-side export/proxy
  regression, model comments and test labels) plus this close.
- `ImageMatteChannel` (`luma` default, `alpha`) and `invert` live on
  `ImageMatteParams` keys, `Effect::ImageMatte`, resolved snapshots and
  `EffectKeyParams`; `ResolvedEffect::to_effect` preserves all three fields so
  keyed passes keep options. `nile effect image-matte --path FILE [--channel
  luma|alpha] [--invert]` (static and keyed) shares the `:cmd` parser;
  invalid channels and valued `--invert` refuse. TUI key list/forms show and
  edit path/channel/invert (per-field toggle) while static add/edit stays
  CLI-only.
- Rendering selects `format=gray` for luma or `format=rgba,alphaextract` for
  alpha, appends `negate` when inverted, then scales and composes through the
  existing `split`/`alphaextract`/`blend=multiply`/`alphamerge` subgraph with
  a unique tag; transition sides and keyed passes inherit options and proxy
  keys include them.
- Project v37 / history v40; `nile project migrate` rewrites
  v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36→v37 (v36 image mattes default to
  luma/non-inverted) and resets pre-v40 histories; old files refuse.
- Tests: parse/model/key tests, timeline chain assertions, ffmpeg graph
  alpha/invert + transition-side subgraph, CLI behaviour (alpha vs luma,
  invert, keyed options, invalid channel, transition-side export/proxy,
  proxy pixels/hash), TUI key form edit, v36 migration defaults and sidecar
  option round-trip; docs/cli/pitfalls/standards/PLAN/history/README/parity
  updated.
- Review: F01.1-F01.3 addressed and verified clean in `2caa0476`.
- Full gate: 4,865 passed, 0 failed, 0 ignored (3,876 default + 989 headless),
  release build and demo pass; docs gate passes after this close.
- Residual risk: alpha extraction uses ffmpeg's `format=rgba,alphaextract`
  (opaque sources read as fully white); still discrete per-key options, no
  animated channel/invert blend.
