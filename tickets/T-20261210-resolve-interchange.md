kind: todo
status: proposed
area: edl
branch:
parent:
blocked-by:

# Resolve interchange: import `.drp`, export `.edl`

## Context
The 2026-12-09 project note asks for both. `nile import-edl` reads a cut list,
and `nile edl` prints the monitor composite, but there is no `.drp` import and
no EDL file export. `docs/clipgen-port.md` currently tells users to convert
`.drp`/`.drt` externally to OTIO or EDL first.

## Acceptance
- [ ] A `.drp` imports into a project (or a documented external converter path
  lands next to `nile`).
- [ ] An export writes an EDL that `nile import-edl` reads back with the same
  cuts.
