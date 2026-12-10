kind: todo
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Drag selection in select mode

## Context
Range ops run through the catalog (`DeleteRange`/`YankRange`/`PasteRange`) and
selection is per sequence, but the note asks for a drag gesture to build the
range. The drag must quantize through the same `Viewport::col` as the playhead.

## Acceptance
- [ ] A drag produces the same range the keys produce; a TUI render test pins
  both ends.
