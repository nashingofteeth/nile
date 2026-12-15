kind: ticket
status: active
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
