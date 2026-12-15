kind: ticket
status: done
area: annotations
branch: feat/text-tool
parent:
blocked-by:

# A text tool (rendered titles, not notes)

## Context

Annotations are notes and markers; `nle-core` has no title or text clip, and
the export graph only knows media clips, gaps and transitions. The settled
shape (2026-12-14):

- A text is a `Segment::Text` on a **video** track, not an overlay list or an
  annotation: it gets an id, exact duration, track order, undo, base-track
  sync, trim/delete/yank/paste and the same clamping rules.
- The **transparent** background is first-class now. `background: None` is
  `yuva420p` text over lower tracks (black on the base track); an optional
  opaque `background: Some(Rgb)` is a full-frame title card.
- Fonts come from a short list of system paths (no bundled font binary), with
  an explicit `font` path override; no font is a typed compile error.
- Editing in v1: add, trim, delete, yank/paste and edit text/style. Split,
  speed, effects and transitions touching text are refused typed.

## Acceptance

- [ ] `Segment::Text { id, duration, text, style }` (project v28,
      `Atom::Text` history v31; old v27/v30 files and sidecars refused). Text
      is video-only and at least one frame; `clamp_project` enforces that.
- [ ] `Action::AddText { track, at, len: TextLen, text, style }` and
      `Action::SetText { target, text, style }` are catalog actions (row,
      `SPECS`/`Cmd`, parity tests); `nile text` and `:text` drive them, with
      `:text` as the only TUI entry (no new key).
- [ ] Text trims clamp to one frame and ripple like a clip; delete, yank,
      paste and edit undo as one entry; base-track length changes sync the
      other tracks. Split, speed, effects, transitions and audio-track text
      are typed refusals and leave the project unchanged.
- [ ] Transparent text renders through `yuva420p` + `drawtext` over lower
      tracks; on the base track it is text over black. An opaque background
      renders a full-frame card. Text is written to a textfile with
      `expansion=none`, style fields are typed (never raw ffmpeg syntax) and a
      missing system font returns a clear compile error.
- [ ] Export compiles text through the graph path (the classic concat path
      stays byte-identical without text). `needs_proxy` covers text;
      `composite_windows` marks a transparent upper-track text over picture
      as `Mix` so the monitor renders the composite rather than a black-backed
      single-segment proxy.
- [ ] `behaviour_text.rs` proves add → export pixels → proxy/preview → undo →
      reload and the CLI/`:cmd` parity; `hostile_text.rs` covers quotes,
      colons, commas, backslashes, `%{…}`, newlines, empty/control text,
      absurd lengths, missing fonts, audio-track/split/speed refusals and the
      version refusal.
- [ ] `docs/pitfalls/text.md` (plus the annotations note distinguishing notes
      from text segments), CLI/TUI docs, the AGENTS action/layout map and the
      full gate are updated.

## Plan

Four commits on one branch, each keeping the tree compiling:

1. **`feat(core): add a text segment to the timeline`** — `TextSegment`,
   `TextStyle { size_pct, color, background: Option<Rgb>, box: Option<Rgb>,
   align, position, font }`; `Segment::Text`, `Atom::Text`, project v28 /
   history v31; `duration()`, validation, clamping, `AddText`/`SetText` and
   trim/paste/yank/delete handling. Let the exhaustive `match` audit every
   `Segment` consumer; typed refusals where text is not media.
2. **`feat(ffmpeg): render text segments through drawtext`** — compile a text
   segment as `color=black@0.0` (or the background colour) → `drawtext` with
   `textfile=`, `expansion=none`, `fontfile=`, `fontsize`, `fontcolor`,
   `text_align`, optional `box`/`boxcolor`, `x`/`y` from position →
   `format=yuva420p`; silence audio; force the multi-track graph. Resolve
   fonts from system paths; `ExportPlan` carries the text payload and the
   export writes temp files and substitutes placeholders in the graph.
3. **`feat(preview): proxy and composite text segments`** — `needs_proxy`
   true for text; per-segment proxy on the base/opaque case; `Mix` window
   when a transparent upper text has picture below. `nile edl`/monitor show
   the rendered text.
4. **`feat(cli): add the text command`** — `nile text` / `:text` grammar and
   TUI command, tests (`behaviour_text`, `hostile_text`), `docs/pitfalls/text.md`
   and the layout/AGENTS map.

Rust concepts to teach: adding a `Segment` variant makes every exhaustive
`match` a compiler-written checklist (no silent catch-all); typed style
(`Rgb`, enums, integer percent) keeps ffmpeg filter syntax out of user data,
and the textfile + `expansion=none` split removes two-layer filtergraph
escaping; alpha is an output-format concern (`yuva420p`), so the compositor
and proxy policy follow from whether a segment is transparent.

## Outcome

Delivered on `feat/text-tool` as five commits (claim `5042f4ba`, code
`2742fe72`, `347ad321`, `0ddab407`, `a7aa4c65`); the full gate passed
(`CHECK_SKIP_INSTALL=1 scripts/check.sh`: 3,838 tests passed, 0 failed,
clippy/doc/budgets/parity clean).

- Model: `Segment::Text(TextSegment { id, duration, text, style })`; typed
  `TextStyle { size_pct, color, background, box_color, align, position, font }`
  (`box` is spelled `box_color` in Rust; JSON carries a nested `Text` object
  with the same fields). Project v28/history v31 (`Atom::Text`); v27/v30
  refused; v25/v26 `project migrate` writes v28.
- Catalog: `Action::AddText { track, at, len: TextLen, text, style }` and
  `Action::SetText { track, target, text, style }` (slot 31/32) plus the
  `text add|set` CLI/`:cmd` grammar and `nile text` clap surface; `:text` is
  the TUI entry (no key).
- Edits: add ripples and base-track syncs; trim clamps to one frame and
  ripples; delete/yank/paste/undo round-trip; split/speed/effects/transitions/
  gap-inside/extend/audio-track are typed refusals that leave the project
  untouched.
- Render: `graph/text.rs` emits `color=black@0.0` (or opaque `0xRRGGBB` base)
  → `drawtext` from `textfile`/`fontfile` placeholders with `expansion=none`
  and typed `text_align`/`x`/`y`/`box` options → `yuva420p`; `ExportPlan`
  carries `TextPayload`s and `materialize_text` writes temp files and
  substitutes escaped paths. Fonts come from `SYSTEM_FONTS`; missing/no font
  are typed compile errors. Any text forces the multi-track graph; the
  classic concat path stays byte-identical without text; audio-only compiles
  skip text.
- Preview/proxy: `needs_proxy` is always true for text; transparent text over
  lower picture is a `Mix` composite window, opaque cards and base-track text
  are single proxy segments; `nile edl`/monitor use the rendered proxy.
- Tests/docs: `behaviour_text.rs` (pixels, EDL/proxy, still, trim/yank/paste,
  undo/reload), `hostile_text.rs` (filter-syntax lookalikes literal, `%{n}`
  not expanded, validation/refusals, version refusal), unit tests for the
  model/catalog/graph/composite/proxy/TUI command, `docs/pitfalls/text.md`,
  annotations note, README, docs/cli.md, AGENTS map, parity snapshots.

Review (`nile-review`) found seven items — AddText past a track end, TUI
extend brackets on a text, text-only `nile edit`, AddText's undo playhead,
the v27 migrate hint, a duplicate shortcoming in the closed ticket, and
token lookalikes in font-path materialisation; all are fixed in `aeefe5d4`
with tests (plus a font mtime in the proxy/span cache keys and escaped
`nile show` text). Re-run gate after the fixes: 3,848 tests passed, 0 failed.

Deviations/notes: the `text` CLI/`:cmd` grammar landed in the first commit so
the per-commit parity tests stayed green (the docs/batteries followed in the
last). `SetText` carries `track` (the ticket sketch omitted it) because
`Target::At`/`Segment` address a track. Local macOS hosts whose `ffmpeg` is
brew's slim build lack drawtext; the text tests fall back to the keg-only
`ffmpeg-full` bin dir when present (`brew install ffmpeg-full` was installed
here), and CI's gpl ffmpeg 9 includes the filter. `nile project migrate`
converts v25/v26 straight to v28; a v27 project file is refused (rebuild).
Residual risk: none known beyond the host ffmpeg build requirement for
drawtext.
