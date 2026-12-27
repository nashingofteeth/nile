kind: ticket
status: done
area: transitions
branch: feat/image-matte
parent:
blocked-by:

# Image/bitmap matte

## Context
The first matte slice added a keyed soft elliptical alpha window; the residual
shape gap is an imported image/bitmap mask. A mask image should render as clip
alpha, preserve prior alpha (so it composes after crop/scale/offset/ellipse
matte), clamp/serialize with its clip, take the proxy path and bump the
project/history schema.

## Acceptance
- [x] `Effect::ImageMatte` is a keyed discrete path like `Lut` (non-empty path
      validation, origin/retime/rebase/serialize), exposed as
      `:effect image-matte --path FILE` / `nile effect image-matte --path FILE`
      (TUI add remains CLI-only like LUT, while the panel lists/removes rows).
- [x] Rendering reads the mask as a luma matte (white keeps, black hides),
      scales it to the current effect canvas, multiplies existing alpha before
      merging it back (`alphamerge` over `alphaextract` + `blend=multiply`), and
      preserves YUV colour. Static and keyed passes compile through unique
      graph tags; transition sides carry it. A mask file's path+mtime is in the
      proxy hash like LUT files.
- [x] Project v36 / history v39; `nile project migrate` rewrites
      v25/v26/v28/v29/v30/v31/v32/v33/v34/v35→v36 and resets pre-v39 history;
      old files refuse. OTIO records the effect as lossy `image-matte`.
- [x] `behaviour_*` proves textured export and composite/single-track proxy
      reveal, prior-alpha composition, keyed mask switching, and missing mask
      failure; core/graph/parse/OTIO/proxy hash tests cover the model.
- [x] Full gate passes and README/docs/pitfalls/standards/parity/PLAN/history/
      ticket are current.

## Plan
- Mirror `LutParams`/`LutKey` with `ImageMatteParams { path }` and
  `ImageMatteKey`, discrete `sample_discrete_path` resolution. Model kind
  `image-matte`; one effect per kind; validation rejects empty path/key list
  order; retime/rebase/scale keep keys anchored like LUT.
- Renderer: `Effect::chain` gains a tagged variant (default tag for pure model
  tests, unique clip/pass tags from nle-ffmpeg) because the mask needs labels.
  The chain emits `movie=filename='<escaped>',format=gray,scale=W:H,
  setpts=PTS-STARTPTS`, splits the main stream into base/alpha source,
  multiplies `alphaextract` by the mask with `blend=all_mode=multiply`, then
  `alphamerge` and continues the remaining filters. Paths reuse the LUT
  two-level escaping. `masks` and `effects_need_geometry` include image matte;
  `has_matte` includes it for the multi-track black-base path.
- Frontends: CLI `--path` moves to router without new flags except existing
  `--path`; `:effect image-matte --path` shares `EffectArgs`; `EffectKeyParams`
  and TUI key-row/form support keep the CLI grammar; TUI add/edit reports
  CLI-only like LUT. Proxy hash renames/generalises LUT path hashing to include
  image matte masks.
- Schema v36/history v39 migration/tests/prose as with matte v35/v38.
- Rust concept: keep the filter graph builder pure and deterministic by
  passing a tag into the chain builder; the ffmpeg graph test pins labelled
  chains and behavior tests pin YUV/alpha pixels.

## Outcome
- Branch `feat/image-matte`, commits `bba76a52` (core model/version,
  renderer subgraph and tests), `47404e77` (CLI/TUI/migration/proxy/front-end
  behavior tests and parity), `724fe55d` (docs/version prose), `5e55e7ec`
  (nile-review fixes: keyed mask mtimes, unique-tag guards, prose/newline)
  plus this close.
- `Effect::ImageMatte` is a keyed discrete luma mask path with the shared
  keyframe/origin/retime/rebase shape, non-empty path validation, CLI
  `:effect image-matte --path`, TUI listing/CLI-only edit and key-row path
  form. Rendering uses a tagged `movie`/`gray`/`scale` +
  `split`/`alphaextract`/`blend=multiply`/`alphamerge` subgraph, preserving
  prior alpha and YUV planes; any image matte forces the multi-track black
  base and proxy path, with mask file path/mtime in the proxy hash. OTIO
  records lossy `image-matte`; the TUI list shows the file name and key rows.
- Project v36 / history v39; `nile project migrate` rewrites v25/v26/v28/
  v29/v30/v31/v32/v33/v34/v35→v36 and resets pre-v39 histories; old files
  refuse.
- Full gate: 4,814 passed, 0 failed, 0 ignored (3,840 default + 974
  headless), release build and demo pass; docs gate passes after this close.
- Residual: luma masks only (no alpha-channel/invert option yet); matte CV
  coverage remains its own residual slice.
