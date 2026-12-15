# Crop keyframes

Read before touching `CropKey`, the keyframe action, or the keyed-crop graph.

- **Geometry is a percentage of the picture.** `effect crop` takes `x`/`y` as
  the top-left and `w`/`h` as the size, percentages of the picture at that
  point in the chain (a crop after scale sees the scaled picture); scale is a
  percentage of the same box (100 = unchanged, downscaling pads
  transparently); offset moves a percentage of the way to the edge (100 =
  fully off-screen). Effects compose in the order added.
- **`at` is authored clip-relative timeline seconds after speed**, not source
  time and not sequence time. A crop also carries an `origin`: the authored
  time at the clip's visible head. A whole clip has `origin = 0`; a split or
  trim-in advances it instead of rewriting keys. The action takes `--at` in
  sequence time, checks it is inside the visible clip, and stores
  `local + origin`; a key outside the clip returns `CropKeyOutside`. A key in
  a head extension's pre-authored hold is authorable: the action and the TUI
  editor (add, move-to-playhead, key form) rebase the line to the visible head
  first (`rebase_crop_to_head`: every key shifts by `-origin`, `origin` becomes
  zero), so the whole visible clip stays keyable and existing keyed frames
  keep their local times. The former static hold becomes a normal head ramp
  from the base window to the first key. The shift is atomic and refused
  (`InvalidEffect` in the action, a notice in the TUI) if any key would
  overflow the rational time bound.
- **Keys are sorted and unique per frame.** Adding at an existing authored
  offset replaces that key. Height snaps to the current rung list at authoring
  only; the model accepts any valid height, so loosening later needs no schema
  change.
- **`w/h` and `x/y` animate on the render lattice.** The authored sparse
  plan keeps a pass's starting size; the rendered plan
  (`timeline::crop_passes_at`) splits a size-changing pass into one-frame
  passes and samples x/y/w/h from the same authored line, so a keyed zoom
  steps the rectangle by at most one frame instead of holding one size.
  Before the first key the static size ramps to the first key; after the last
  key it holds. `crop_passes` stays the authored plan for the UI and cut
  helpers.
- **Ease belongs to the destination key.** `CropKey.ease` shapes the move
  *ending* at that key, so the head ramp uses the first key's ease. `linear`
  (the default) keeps the exact-rational model path and the byte-identical
  graph expression; `smoothstep` evaluates `t*t*(3-2t)` as `f64` in the
  model and as an expanded integer-coefficient expression on the same frame
  lattice in the renderer, so a cut still replays the authored line. Author
  it with `--ease linear|smoothstep` (`smooth` is an alias); the TUI panel
  toggles the destination key's ease with `e`.
- **The TUI editor keeps Normal motions.** The crop-key list (`K` on a keyed
  crop, or Enter on it in the effects panel) forwards every other key to
  normal: `↑`/`↓` pick a key and jump the playhead to it, `←`/`→` move it a
  frame (Shift/Ctrl for a second, digits count), `m` snaps it to the
  playhead, `Enter` edits clip-relative time/x/y/w/h, `a` adds at the
  playhead, `e` toggles ease, `x` deletes (the last key is kept). While the
  editor is open each key draws a magenta diamond on the marker row through
  the same quantizer as the playhead (`crop_key_marks`); a real check verdict
  or the playhead keeps the shared cell. Editor times are clip-relative
  (0 = clip start), so a clip that starts later still edits in `0..duration`.
- **One planner, clamped at every consumer.** `timeline::crop_passes` owns the
  authored ranges, the local visible slice (`render_start`/`render_end`) and
  the origin; `crop_passes_at` densifies size changes for the exporter and the
  checks. The exporter formats the rendered passes and quantizes each window
  with `timeline::window_size_pixels` (`crop=pw:ph`), while
  `subject-in-frame` samples `CropPass::window_at`, clamps it
  (`clamp_crop_window`), takes the same even `pw:ph` size and the
  chroma-aligned start, and reserves half a source pixel around the margin
  (a box within it fails); sizing it needs the asset's probed frame size.
  `work-in-frame` judges only a static chain; a keyed window is the output
  picture, not a box placed on a canvas.
  `crop_stable` takes its movement/rate from the sparse authored plan (the
  key-pair slope times the ease's peak factor — 1.5 for smoothstep — even when
  the pass is cut at `render_end`) and its size check from the dense render
  plan; a keyed zoom therefore needs `--no-hold-size`. `crop_window_at`
  samples the sparse plan for the UI. Validation rejects negative/non-increasing
  keys at load/save **and** the effect edit boundary (`InvalidEffect`); the
  planner asserts that order before sorting and skips a negative start
  defensively in release.
- **Interpolation window vs render window.** A pass ramps x/y over its
  authored `start..end` and renders only `render_start..render_end`, clipped
  to the visible clip. Key times are never clamped or skipped: a key at/past
  the end is the previous pass's interpolation endpoint, rendered only up to
  the duration, and a lone past-end key still defines the head ramp (it does
  not hold the base). A tail trim therefore cuts the animation instead of
  compressing it: keys 0/2 s trimmed to 1 s still show the original value at
  0.5 s. A proxy tail slice likewise keeps the keys and only moves the
  visible window.
- **The head is the origin.** Split/trim-in/head-extend/paste-head move
  `origin` (negative when material is revealed before the authored head,
  where the static base holds until a key is authored there; that authoring
  rebases the line to the visible head as above); retime scales key offsets **and** origin so
  the same source frame keeps its key. No cut samples a window into a new key:
  both halves keep the authored key list and the renderer replays the same
  authored expression with a frame offset. That makes a second/arbitrary cut
  frame-identical to the un-cut render
  (`a_right_rebase_keeps_the_authored_keys_and_the_uncut_window`,
  `a_cut_keeps_the_authored_pass_and_only_clips_its_render_window`, and
  `a_second_arbitrary_cut_matches_the_uncut_render`).
- **A keyed crop is alone.** Adding another effect to the clip is refused
  (`KeyedCropExclusive`), and so is a transition beside it
  (`KeyedCropTransition`); the renderer repeats the refusal as a backstop.
  A static `effect crop` edit over keys is refused
  (`CropKeysWouldBeLost`) — add a key, or clear the effect first.
- **Both axes are window axes; neither is fixed at full height.** A crop
  window keeps one axis at 100% to match a wider or narrower target: a 16:9
  source reaches 9:16 with `h=100`, `w=31.64`; a 4:3 source reaches 16:9
  with `w=100`, `h=75`; and a vertical source reaches a landscape sequence
  with `w=100`, `h = source_aspect / target_aspect` (31.64 for 9:16 into
  16:9; the key action snaps it to a rung, so a hand-authored 9:16 key is
  33). A **keyed**
  window is the output picture and the pass graph scales/pads it with the
  sequence fit, so a height window fills the frame; a **static** crop keeps
  the picture where it is and a following scale only fills a centred band,
  so the keyed window (the clip expert's landscape plan) is the reframe path.
  The expert's audit calls a crop that keeps neither axis full "scaled"; a
  target-aspect window is not one.
- **Do not stack a filling scale onto a keyed window.** A height window needs
  no scale to reach the output aspect, and a keyed crop cannot be mixed with
  another effect: `KeyedCropEffects` refuses the render,
  `subject-in-frame`/`work-in-frame` answer unverifiable, and the composite
  must never be sampled.
- **Height snapping respects `y`.** A key chooses the nearest rung that fits
  below `y`; no fitting rung is `CropKeyHeight`, not a corrupt timeline.
- **Passes are frame-aligned and concatenated**. Each pass crops its moving
  window and maps that **window** directly onto the output with the sequence
  fit (`fit_chain`: the same `scale`/`pad`/`crop` every ordinary clip gets);
  it is never placed back on the source canvas, which a `cover` fit would
  centre-crop and turn an off-centre pan into black. A **deliverable** scales
  the source to 2× before the crop and downscales the window with lanczos, so
  a slow move has half-source-pixel steps; previews (proxies, the Play stream
  and stills) render the keyed crop at 1× since `RENDER_VERSION` 13→14
  (`a_preview_keyed_window_is_not_supersampled`). `subject-in-frame` still
  judges the authored source window. `Stretch` stays the plain `scale`; `contain` pads the window
  (transparent on an overlay) and `cover` centre-crops it. The renderer runs `fps` before `crop`, so expression frame
  `n` is the project frame lattice; every pass uses the same expression and
  constant frame offset. Authored keys land on the action frame grid, so a cut does not add
  or drop a boundary frame. Proxy hashes serialize the clip, so origin and
  key list are part of the cache key (`RENDER_VERSION` 11→12 moved for this
  graph change, and 13→14 for the 1× preview).
