kind: ticket
status: done
area: sequences
branch: feat/select-mode-drag
parent:
blocked-by:

# Drag selection in select mode

## Context
Range ops run through the catalog (`DeleteRange`/`YankRange`/`PasteRange`) and
selection is per sequence, but the note asks for a drag gesture to build the
range. The drag must quantize through the same `Viewport::col` as the playhead.

## Plan
- Factor the frame layout out of `panels::render` so the timeline hit test and
  render share one `FrameAreas`; resolve a mouse cell to `(track, bar column,
  view)` through the same viewport and track-row window as the renderer.
- Resolve a drag column to the whole segment whose drawn cells contain it,
  using the same `Viewport::col` boundary columns as `draw_track_row` and the
  same `VisualState` range as the key motions (click/drag starts on the pressed
  track).
- Mouse events in `run`: enable mouse capture on terminal init (disable on
  restore/import-picker handoff), route left Down/Drag/Up on a track row to a
  pure `keys::mouse` handler. Down starts Visual at the hit segment (and makes
  its track active), Drag extends, Up finalizes; other modes/buttons/areas are
  ignored.
- Tests: rendered edge-cell selection and column bands through `Viewport::col`;
  mouse drag range equals `v` + motion range; full-render test pins the selected
  yellow cells' start and end columns; multi-track gutter/row, edge/empty-track,
  cancelled-press and terminal-restore guard cases.

## Acceptance
- [x] A drag produces the same range the keys produce; a TUI render test pins
  both ends.

## Outcome
Branch `feat/select-mode-drag`, commits `27c1c58f`, `5b9648ba`, `5b2da8e0`,
`d19d94cc`, `1dd7f9d1`, `f3cfeaeb` (plus this close). The dashboard frame
rects are shared through `panels::frame_areas`; the timeline hit test shares the
rendered border/gutter/track-window/filmstrip/waveform/marker layout and
resolves a column to the same drawn segment band `draw_track_row` uses through
`Viewport::col`. Mouse capture is enabled with the terminal behind a
`TerminalRestore` Drop guard (panic hook, import-picker handoff and error paths
restore once). Left Down/Drag/Up on a track row in Normal or Visual starts or
extends the same inclusive `VisualState` segment range as the keys, makes the
pressed track active, keeps the pressed track across vertical drags, and arms
`App.mouse_drag` so a failed press, cancelled gesture or modified release cannot
mutate an unrelated selection. Other modes, right/middle buttons, gutter and
marker rows are ignored.

Tests: `crates/nle-cli/src/tui/tests/visual_drag.rs` proves drag range equals
`v` + `j`, renders the selected yellow cells pinned to `Viewport::col` at both
ends and checks the marker row/playhead column; covers a rounded-down segment
edge selecting the drawn segment, release without Drag, modified release,
cancelled/failed gestures, multi-track gutter/row mapping and ignored
modes/areas. `crates/nle-cli/src/tui/tests/run_lifecycle.rs` covers restore
guard drop/suspend/resume. `PITFALLS.sequences.041` guards the rule; README and
the sequences note are updated and PLAN backlog adjusted.

Review: `nile-review` found F01.1–F09.2 (rounded-down edge click, drag
lifecycle gaps and modified release, terminal restore on error paths,
tautological marker assertion, ticket/README drift); all fixed across
`d19d94cc`, `1dd7f9d1`, `f3cfeaeb` and final pass was clean. Full branch gate
(`CHECK_SKIP_INSTALL=1 scripts/check.sh`): 4,734 passed, 0 failed, 0 ignored
(3,788 default + 946 headless), clippy default+headless/rustdoc/release
build/demo and python suites pass; local shellcheck skipped (CI strict).

Residual: drags leaving the timeline bar/rows freeze at the last in-bar column
(deferred; not required by the ticket); there is no persisted per-sequence
selection outside Visual mode (range ops remain whole-segment catalog actions).

Friction: the rendered-column quantizer rounds segment boundaries to cells, so
the naive column-left-edge time inverse can select the previous segment; the
hit test now maps columns to the drawn segment bands directly. `command_key`
mode allowlists and drag-armed session state are easy to miss in a new mode;
`handle_key` now clears the drag on every key.
