kind: todo
status: dropped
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

## Outcome

Dropped 2026-12-20 as superseded by the landed Resolve OTIO handoff
(`T-20261217-resolve-otio-export`: `nile export-otio` / `nile import-otio`,
pinned by tests and a Resolve 21.0.2 smoke run) and the `.drp` boundary settled
by `T-20261217-atem-drp-import`: ATEM switcher-state `.drp` logs import via
`nile import-atem`, while genuine Resolve project `.drp` archives stay
external and `docs/clipgen-port.md` gap 3 documents the OTIO/EDL conversion
path. The EDL export round-trip is declined: CMX3600 is cuts-only and less
capable than `export-otio`, with no in-repo consumer. File a separate narrow
ticket if CMX3600 export is later needed for another tool.
