# Text titles

Read before touching `Segment::Text`, `TextStyle`, `nile text`, or the
drawtext graph path.

- **A title is a segment, not an annotation.** `Segment::Text(TextSegment)`
  lives on a video track with an id, exact `duration`, `text` and typed
  `TextStyle`; notes and markers stay metadata (`docs/pitfalls/annotations.md`).
  It shares the clip/transition id space (`next_clip_id`), history
  (`Atom::Text`), base-track sync, trim/ripple, yank/paste round-trip, delete
  (gap left behind / ripple) and one-entry undo. Project v30 / history v33;
  old files are refused (compatibility: none); v25/v26/v28/v29 migrate to v30.
- **Style is typed data, never ffmpeg syntax.** `Rgb` bytes, `TextAlign`,
  `TextPosition`, integer `size_pct` (percent of frame height, `1..=100`),
  optional `background`/`box_color` and an optional explicit `font` path.
  Validation refuses empty text, other control characters (newline/tab are
  allowed), more than `MAX_TEXT_BYTES`, empty/control font paths and
  out-of-range size. Text sits on video tracks only and a project with an fps
  refuses a text shorter than one frame (`clamp_to_media`/`purge_stumps` snap
  or drop sub-frame text like a transition).
- **v1 edit refusals are typed and leave the project unchanged.** Split
  (`TextSplit`), speed (`TextSpeed`), effects (`TextEffects`), transitions
  touching a text (`TextTransition`), extend (`TextExtend`), audio-track text
  (`TextNeedsVideo`), and inserting a gap/paste that would cut inside a text
  (`TextSplit`). A trim clamps to one frame and ripples like a clip.
- **Rendering is drawtext over a flat base.** `graph/text.rs` lowers a text to
  `color=c=black@0.0` (or `0xRRGGBB` for an opaque background) →
  `format=rgba` → `drawtext=fontfile=…:textfile=…:expansion=none:fontsize=…:
  fontcolor=…:text_align=…:x=…:y=…[:box=1:boxcolor=…:boxborderw=…]` →
  `format=yuva420p`. `expansion=none` plus a textfile keeps quotes, colons,
  commas, backslashes and `%{…}` literal; user text never enters the filter
  graph. Audio is silence.
- **Placeholders keep compile pure.** The compiled graph carries tokens
  `__NILE_TEXT_<n>__` / `__NILE_FONT_<n>__` and `ExportPlan.texts`
  (`TextPayload`) holds the text and resolved font. The exporter writes a
  temp file per payload and substitutes filter-escaped paths
  (`materialize_text`), keeping the temp files alive until ffmpeg exits.
  System fonts come from `SYSTEM_FONTS`; an explicit missing font is
  `CompileError::MissingFont`, no candidate is `NoSystemFont`.
- **Transparency is an output-format decision.** A transparent text renders
  `yuva420p`: over lower tracks the compositor overlays glyphs, on the base
  track it is text over black. An opaque `background` is a full-frame card.
  Any text forces the multi-track graph so the classic single-track concat
  stays byte-identical without text; `compile_audio_only` ignores text.
- **The monitor proxies text.** `needs_proxy` is always true for text, and
  `composite_windows` picks a text as visual material: a transparent text
  over lower picture is a `Mix` window (the single-segment proxy would be
  black-backed), while an opaque title card and a base-track text are single
  `Segment` windows. `nile edl` therefore prints the proxy entries.
- **Local ffmpeg needs freetype/drawtext.** The Linux gate's downloaded ffmpeg
  plus build has it; a slim build without libfreetype fails at render with
  `No such filter: 'drawtext'`. The graph compiles and unit tests run without
  the filter; `behaviour_text`/`hostile_text` cover the rendered pixels and
  hostile payloads.
