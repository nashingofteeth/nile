# Effect keyframes

Read before touching `Effect`, `Keyframe<P>`, the effect-key action, or the
effect stack compiler. Crop keyframes are one case of this general model.

- **One keyframe shape for every effect kind.** Every `Effect` variant
  (`Crop`, `Scale`, `Offset`, `Eq`, `Lut`) keeps its static base fields and
  may also carry `keys` plus its own `origin`. `Keyframe<P>` is
  `{ at, ease, params }`, with the parameter snapshot flattened in JSON, so a
  crop key still serializes as
  `{ "at": "…", "ease": "…", "x": …, "y": …, "w": …, "h": … }` and every
  other kind uses the same `at`/`ease` with its own fields. The aliases are
  `CropKey = Keyframe<CropWindow>`, `ScaleKey = Keyframe<ScaleParams>`,
  `OffsetKey = Keyframe<OffsetParams>`, `EqKey = Keyframe<EqParams>` and
  `LutKey = Keyframe<LutParams>`; `Keyframe<P>` derefs to its params so
  `key.x`-style reads keep working. Static effects omit `keys` and `origin`
  when serialized; `Effect::crop`/`scale`/`offset`/`eq`/`lut` build static
  effects.
- **One effect per kind, but every kind composes.** Adding a second effect of
  the same kind still replaces/edits that row; different kinds stack in list
  order, and any of them may be keyed. A keyed crop beside `eq`, `scale`,
  `offset` or `lut` is an ordinary clip; there is no keyed-crop-only exclusivity
  error. A static edit over an effect with keys is refused rather than
  silently dropping them (for crop, `EffectKeysWouldBeLost`) — add/remove a key
  or clear the effect first. A transition beside an animated effect is still
  refused for this slice.
- **Resolution is pure and per effect.** `Effect::at(local)` returns a closed
  `ResolvedEffect` snapshot and `Effect::resolved_stack(effects, local)` maps
  the whole stack in order; `ResolvedEffect::to_effect` lowers a snapshot to a
  static effect. With no keys the static fields hold. Otherwise the authored
  time is `local + origin`: before the authored head the base holds; an exact
  key returns its snapshot; between keys the previous snapshot (or the base
  for the head ramp) interpolates to the destination key with **that key's**
  ease; after the last key the last snapshot holds. Numeric parameters
  interpolate (including crop `w`/`h` on the frame lattice); `Lut.path` is
  discrete and holds the latest keyed path at or before the sample (no
  crossfade in v1). Linear uses the exact-rational path; smoothstep evaluates
  `t*t*(3-2t)`. `Ease` belongs to the destination key, so the head ramp uses
  the first key's ease.
- **`at` is authored clip-relative timeline seconds after speed**, not source
  time and not sequence time. `origin` is the authored time at the clip's
  visible head (`local + origin` is authored time): a whole clip has
  `origin = 0`; a split or trim-in advances it instead of rewriting keys; a
  head extension makes it negative, so the static base holds until the
  authored head, and authoring a key in that pre-authored hold rebases the
  line to the visible head first (every key shifts by `-origin`, `origin`
  becomes zero) so visible key times do not move. The shift is atomic and
  refused if any key would overflow the rational time bound. Keys are sorted,
  strictly increasing, and non-negative; adding at an existing authored offset
  replaces that key. `origin` is a signed exact rational bounded by
  `MAX_TIMELINE_SECONDS`; static effects always keep origin zero.
  Split/trim-in/head-extend/paste-head move `origin` for every keyed effect;
  retime maps every key and origin through source time so the same source
  frame keeps its key; a pure duration scale scales key offsets and origin.
- **Validation is per kind for every key.** `Effect::validation_error` checks
  the base fields and every key's own parameter bounds (crop window inside
  0..100, scale 1..=1000%, offset −100..=100%, eq brightness/contrast/
  saturation bounds, LUT times only), non-finite values, strictly increasing
  non-negative key times, and the bounded origin. It runs at load/save and at
  the effect edit boundary (`InvalidEffect`). Crop height snapping (`CROP_RUNGS`)
  is an authoring restriction only: a key chooses the nearest allowed height
  that fits below `y`; no fitting rung is a typed authoring refusal, not a
  corrupt timeline. The model accepts any valid height, so loosening later
  needs no schema change.
- **Crop is a canvas-space stack effect, not a reframe shortcut.** Crop is a
  window `{x, y, w, h}` in percentages of the picture at that point in the
  chain (`w`/`h` size, not insets); the kept picture stays where it is on the
  canvas and the surrounding strips become transparent, so a lower track shows
  through. Scale is a percentage of that current box (100 = unchanged;
  downscaling shrinks about its centre and pads transparently, >100 is a
  zoom); offset moves a percentage of the way to the edge (100 = fully
  off-screen); `eq`/`lut` leave geometry alone. Effects compose in the order
  added, and the sequence fit maps the canvas at the end. A static and a keyed
  crop share this meaning — there is no "the window is the output picture"
  stage. The clip expert's planner now authors the canvas-space window and adds
  fit-aware placement after it: `Offset` centers the cropped picture box and
  `Scale` sizes it to the fit's visible viewport (`cover`'s centered
  target-aspect viewport with resampling headroom, or stretch's full source
  canvas non-uniformly), omitting identity placement; a landscape reframe over
  a `contain` derivation overrides that fit to `cover`. The adapted planner is
  [T-20261215-clip-expert-reframe](../../tickets/done/T-20261215-clip-expert-reframe.md)
  (the legacy link target moves with the closed ticket); existing keyed-crop
  plans authored against the old reframe path need re-planning / re-rendering.
- **Both axes are window axes; neither is fixed at full height.** A crop
  window keeps one axis at 100% to match a wider or narrower target: a 16:9
  source reaches 9:16 with `h=100`, `w=31.64`; a 4:3 source reaches 16:9 with
  `w=100`, `h=75`; and a vertical source reaches a landscape sequence with
  `w=100`, `h = source_aspect / target_aspect` (31.64 for 9:16 into 16:9; the
  key action snaps it to a rung, so a hand-authored 9:16 key is 33). The
  window is placed on the source canvas and the sequence fit then maps that
  canvas, so under `cover` a window in a cropped-away band loses the margin.
  The expert's audit calls a crop that keeps neither axis full "scaled"; a
  target-aspect window is not one; the expert audit reads the authored `Crop`
  window from the stack, not the placement effects.
- **Checks resolve the stack at each sampled frame.** `subject-in-frame` and
  `work-in-frame` call `Effect::resolved_stack(effects, local)` (via
  `Effect::at`, honoring each effect's origin) at `timeline_offset_of(source)`
  and feed the static-lowered chain to the export's own `Effect::geometry`
  tracker; `crop_stable` reads the authored crop plan. Colour effects leave
  geometry alone, so a keyed crop + keyed `eq` checks correctly at every
  frame. Keyed `scale`/`offset` geometry lowers through the same static
  tracker and is modeled per frame; `subject-in-frame` maps `cover` by
  intersecting the projected box with the fit's centered viewport, and
  `work-in-frame` projects the resolved box through the fit. Blends remain the
  unverifiable case; never sample the composited render. Details:
  `docs/pitfalls/analysis.md`.
- **Rendering: one stack compiler, frame-aligned passes.** The static no-key
  chain stays byte-identical. Any keyed clip resolves the stack per project
  frame and emits one frame-aligned `select` pass per frame (the deferred
  expression fast path for crop x/y and `eq` is not implemented yet);
  deliverables render at 2× and previews at 1×, then concatenate and renumber
  PTS contiguously. Previews
  (proxies, Play stream, stills) render at 1×; deliverables keep the 2× source
  supersample. Per-pass scale/fit filters pin swscale `threads=1`: each pass
  renders one frame, and default-threaded contexts across hundreds of passes
  exhaust the per-user thread limit (`Failed initializing scaling graph`). `RENDER_VERSION` moved 14→15 for the stack semantics and
  canvas-space crop, so old proxy/still cache entries are abandoned; proxy
  hashes include every effect's JSON key list and origin. A transition beside
  an animated effect is still refused for this slice.
- **Compatibility: current v30/history v33.** Project files are v30 (v30
  carries the dip color) and history sidecars are v33. v29 generalized
  keyframes to every effect kind; history v32 carries keyed effects of every
  kind. `nile project migrate` converts v28/v29 to v30: v28's flat `Crop.keys`
  already use the generic flat keyframe shape, so keys and origin carry over
  unchanged, and static effects gain no keys or origin. A pre-v33 history
  sidecar is backed up and reset (it cannot be replayed); project v27 remains
  rebuild-only and later versions are refused. There is no silent migration,
  by design: rebuilding with `./demo.sh` remains the fallback for other bumps.
- **Interpolation window vs render window.** A crop pass ramps over its
  authored `start..end` and renders only `render_start..render_end`, clipped
  to the visible clip; key times are never clamped or skipped, so a key at or
  past the end is still the previous pass's interpolation endpoint. A tail
  trim cuts the animation instead of compressing it; a proxy tail slice keeps
  the keys and only moves the visible window.
- **The TUI/CLI editor is generic.** `K` on a keyed effect in the effects
  panel (or Enter on it) opens the effect-key list; the same Normal motions
  apply: `↑`/`↓` pick a key and jump the playhead to it, `←`/`→` move it a
  frame (Shift/Ctrl for a second, digits count), `m` snaps it to the playhead,
  `Enter` edits the selected effect's clip-relative time and parameters, `a`
  adds a key at the playhead, `e` toggles ease, `x` deletes (the last key is
  kept). While open each key draws a magenta diamond on the marker row through
  the same quantizer as the playhead; a real check verdict or the playhead
  keeps the shared cell. Editor times are clip-relative (0 = clip start), so
  a clip that starts later still edits in `0..duration`. The action, CLI and
  `:cmd` spellings address the effect kind and carry `--at`/`--ease` for every
  kind; their exact grammar lives in `docs/cli.md`.
