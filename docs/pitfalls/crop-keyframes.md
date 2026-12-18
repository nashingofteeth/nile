# Effect keyframes

Read before touching `Effect` keyed variants, `Effect::resolved_stack`/`at`, the graph compiler or the effects popup. Registry: `PITFALLS.crop-keyframes.*`.

Every `Effect` variant shares one keyframe shape and composes once per kind (`EffectKeyParams`, `Effect::at(local)` closed-range interpolation); resolution is pure and per effect, while the TUI/CLI editor is generic over the kind. Authors write `at` as clip-relative timeline seconds after speed, not source seconds; `set_speed` re-maps keys through the source boundary (`Clip::retime_crop_keys`) so a key stays on its source frame across a blend. Validation is per kind for every key and refs `Effect::geometry`; crop is a canvas-space stack window (both axes independent, not a full-height reframe) resolved against the source canvas and mapped through sequence `fit`.

Checks resolve the stack at each sampled frame (`subject-in-frame`, `crop-stable`, `work-in-frame`), never sampling the composite. Rendering uses one stack compiler with frame-aligned passes: the static no-key case is byte-identical, and a keyed pass ramps over its interpolation window. Compatibility is project v30/history v33; old files are refused. Guards: `crates/nle-core/src/timeline/crop.rs`/`tests/effect_stack.rs`, `crates/nle-core/src/edit/tests/speed.rs`, `crates/nle-ffmpeg/src/graph/tests/compile.rs`, `behaviour_keyed.rs`.
