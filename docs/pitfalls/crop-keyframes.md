# Crop keyframes

Read before touching `CropKey`, the keyframe action, or the keyed-crop graph.

- **`at` is clip-relative timeline seconds after speed**, not source time and
  not sequence time. The action takes `--at` in sequence time and checks it
  is inside the clip; a key outside returns `CropKeyOutside`.
- **Keys are sorted and unique per frame.** Adding at an existing offset
  replaces that key. Height snaps to the current rung list at authoring only;
  the model accepts any valid height, so loosening later needs no schema
  change.
- **`w/h` step, `x/y` animate.** A pass has constant pixel geometry; a key
  whose size differs from the previous one starts a new pass. Between keys
  x/y interpolate with a filter expression. Before the first key the static
  size is held and x/y move toward the first key, clamped to the available
  travel (the window never pre-shrinks); after the last key it holds.
- **One planner, clamped at every consumer.** `timeline::crop_passes` owns the
  raw ranges, interpolation windows and render ends: the exporter formats its
  passes, the CV checks sample `CropPass::window_at` **and then clamp** it
  (`clamp_crop_window`), `crop_stable` takes its movement/rate from the pass
  plan (the authored key-pair slope, even when the pass is cut at
  `render_end`), and `crop_window_at` (rebase) samples it too before writing a
  key. Validation rejects negative/non-increasing keys at load/save **and** the
  effect edit boundary (`InvalidEffect`); the planner asserts that order
  before sorting and skips a negative start defensively in release.
- **Interpolation window vs render window.** A pass ramps x/y over its
  authored `start..end` and stops rendering at `render_end` (`end` capped at
  the clip duration). Key times are never clamped or skipped: a key at/past
  the end is the previous pass's interpolation endpoint, rendered only up to
  the duration, and a lone past-end key still defines the head ramp (it does
  not hold the base). A tail trim therefore cuts the animation instead of
  compressing it: keys 0/2 s trimmed to 1 s still show the original value at
  0.5 s. A proxy tail slice likewise keeps the keys and only re-bases the
  offset.
- **The head is the origin.** Split/trim-in/head-extend re-base keys onto the
  new head (the cut value becomes the key at 0); retime scales key offsets so
  the same source frame keeps its key. A *left* cut (split/slice/paste head)
  keeps the key list untouched: only `render_end` shortens, so the left half
  uses the same expressions as the un-cut clip and matches it frame for frame,
  including half-integer authored values like `--x 42.5`. The *right* half
  re-bases (drops keys at/before the cut, shifts the rest, samples the cut
  window as the key at 0). That sample is computed as an exact rational, not
  an f64 round-trip: `CropPass::window_at` evaluates the affine window over
  the f64 endpoints as rationals and converts to f64 once (correctly rounded
  when the reduced pair fits 53 bits, as in the 24/30 fps batteries), so the
  re-based key stays on the authored line and the tested splits match the
  un-cut render frame for frame
  (`a_right_rebase_keeps_the_cut_window_and_the_authored_line`,
  `a_split_matches_the_uncut_render_at_30fps/24fps`). The renderer still
  evaluates the shortened pass's ramp in f64, so a *different* cut can still
  land a half-pixel differently; the battery pins the documented cuts, not
  every possible one.
- **A keyed crop is alone.** Adding another effect to the clip is refused
  (`KeyedCropExclusive`), and so is a transition beside it
  (`KeyedCropTransition`); the renderer repeats the refusal as a backstop.
  A static `effect crop` edit over keys is refused
  (`CropKeysWouldBeLost`) — add a key, or clear the effect first.
- **Height snapping respects `y`.** A key chooses the nearest rung that fits
  below `y`; no fitting rung is `CropKeyHeight`, not a corrupt timeline.
- **Passes are frame-aligned and concatenated**, cropped/padded back to the
  canvas with `overlay`, then normalized to the output size. Authored keys
  land on the action frame grid, so a cut does not add or drop a boundary
  frame. Proxy hashes serialize the clip, so the key list is part of the cache
  key.
