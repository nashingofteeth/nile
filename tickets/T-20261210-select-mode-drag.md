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
- Extend `Viewport` with `time_at_col`, the inverse of `col`: drag columns
  become timeline seconds, snap through `grid_time`, then resolve the whole
  segment under that time on the pressed track (`VisualState`), so the range is
  exactly what the key motions build.
- Mouse events in `run`: enable mouse capture on terminal init (disable on
  restore/import-picker handoff), route left Down/Drag/Up on a track row to a
  pure `keys::mouse` handler. Down starts Visual at the hit segment (and makes
  its track active), Drag extends, Up finalizes; other modes/buttons/areas are
  ignored.
- Tests: `Viewport::time_at_col` inverse quantization; mouse drag range equals
  `v` + motion range; full-render test pins the selected yellow cells' start
  and end columns through `Viewport::col`; multi-track gutter/row hit test and
  ignored-mode cases.

## Acceptance
- [ ] A drag produces the same range the keys produce; a TUI render test pins
  both ends.
