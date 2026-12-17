kind: ticket
status: active
area: otio
branch: feat/import-otio-mappings
parent:
blocked-by:

# Import OTIO dissolves and sequence point markers

## Context

`nile export-otio` now writes Resolve-compatible `Transition.1`
(`SMPTE_Dissolve`) between clip neighbours and `Marker.2` sequence point
markers on the top-level `tracks` Stack, while `import-otio` still treats
every transition as an unsupported warning and ignores Stack markers. Close
the loop so a nile OTIO export (and a compatible standard OTIO document)
imports back into the same dissolves and sequence markers; unsupported
transition types, markers with duration, and transitions whose clip sides
lack media handles stay warnings.

## Acceptance

- [ ] `otio::parse` reads the Stack `markers` array: `Marker.2` entries with
  a zero-duration `marked_range` become `OtioMarker { name, time }`; bare
  names stay `None` titles, and markers with non-zero/range durations or
  malformed ranges are warnings rather than fatal. Other marker schemas and
  non-marker values warn and are skipped.
- [ ] `otio::parse` reads `Transition.1` entries whose `transition_type` is
  `SMPTE_Dissolve` with non-negative whole/rational `in_offset`/`out_offset`
  and a positive sum; unknown types/malformed transitions stay warnings and
  are skipped with the clips left intact.
- [ ] `otio::build` maps each valid dissolve between two `Clip` neighbours into
  visible left clip + `Segment::Transition(Dissolve)` + visible right clip:
  trim `in_offset × left.speed` from the left source tail and
  `out_offset × right.speed` from the right source head, take transition
  duration as `in_offset + out_offset`, and construct side spans of
  `duration × neighbour_speed` from the neighbours' media handles. A
  transition needing material before/after the available range or leaving a
  neighbour non-positive is skipped with a warning (clips stay as parsed).
  The parsed OTIO from an exported dissolve (and both-end dissolves) builds
  back to the original nile timeline.
- [ ] `import-otio` adds imported Stack point markers as open sequence
  annotations (`Anchor::Sequence`, marker text from name, empty name bare)
  with current provenance; an append shifts marker times by the existing
  sequence end so appended documents stay aligned. Existing project markers
  are preserved on append; a fresh import replaces the timeline and starts
  empty.
- [ ] CLI `behaviour_export_otio` round-trips a dissolve + titled/bare
  sequence markers through `export-otio` → `import-otio` and asserts the
  timeline transition/sides and annotations; an `--append` case checks marker
  time shifting. Core `otio`/`otio_export` tests cover parsing, inverse math,
  warnings for unsupported transitions/types and range markers.
- [ ] Docs update `docs/pitfalls/otio.md` import/export rules and CLI note;
  ticket Outcome records verification totals and residual limits.

## Plan

- Keep exact-rational inverse math in `nle-core/src/otio.rs`, split into a
  small parse representation (`OtioItem::Transition(OtioTransition)` and
  `OtioMarker`/`OtioDoc.markers`) plus a `map_dissolve` helper shared by
  validation and `build`.
- Parse `available_range` start/end into `OtioClip` so a dissolve side can be
  checked against real media handles; our exporter's ranges leave the split
  offsets as clip extensions and the inverse covers the rest through those
  handles.
- In `nle-cli`, add markers after timeline build/append with offset (append
  end) and provenance now; keep read-only warnings flowing through
  `CommandReport`.
- Rust concept: a total parse tree (`OtioItem`/`OtioMarker`) keeps
  unsupported constructs as warnings at the boundary; the build projection
  uses checked rational subtraction/multiplication so a hostile OTIO range
  cannot panic or produce a negative side span.

## Outcome
