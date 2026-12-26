kind: ticket
status: active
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
- [ ] A drag produces the same range the keys produce; a TUI render test pins
  both ends.
