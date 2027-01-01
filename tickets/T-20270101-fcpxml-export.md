kind: ticket
status: proposed
area: otio
branch:
parent:
blocked-by:

# FCPXML export

## Context
Interchange today is CMX3600 EDL import/ATEM import, OTIO import/export for
Resolve, and a lossy-warning policy (`docs/pitfalls/otio.md`). Final Cut Pro
(and tools that read FCPXML) has no path. FCPXML is XML with explicit timeline
/asset/spine resources; it needs a deliberate mapping and the same baked-media
escape hatch OTIO export uses for effects.

## Acceptance
- [ ] `nile export-fcpxml OUT.fcpxmld|OUT.fcpxml` writes a deterministic,
      atomically published document from one sequence (active or
      `--sequence N`, read-only on the project) with media references,
      tracks, gaps, clip in/out, speed (time-map or documented warning),
      transitions mapped where representable, and markers/chapters where
      representable.
- [ ] Lossy features (keyed/static effects unless baked, text, adjustments,
      captions, unrepresentable transitions/links) produce typed warnings;
      `--strict` refuses without touching an existing output, consistent with
      `export-otio`.
- [ ] `--bake-effects` reuses the OTIO baked-media path (or a shared helper)
      to render effect spans to media and reference those files; failure
      restores previous output like the OTIO publish path.
- [ ] Output validates against an XML schema/fixture parser and imports into
      Final Cut Pro per a documented smoke run (version recorded, like the
      Resolve smoke run); XML escaping/unicode/`&` paths covered.
- [ ] Tests: `nle-core` serializer unit tests (structure, escaping, time
      rationals), `crates/nle-cli/tests/behaviour_export_fcpxml.rs` including
      hostile paths and atomic failure; docs `docs/pitfalls/otio.md` or a new
      interchange note updated with guards.

## Plan
- Keep FCPXML generation pure in `nle-core` (no paths/process), with the CLI
  probing assets and writing files; share time-rational formatting with OTIO.
- Map only what is verified in the target app; downgrade the rest to typed
  warnings rather than guessing, following the OTIO rule that interchange is
  never silently lossy.
- Rust concept to teach: an explicit feature-support matrix type driving both
  warnings and `--strict`, instead of scattered conditionals.

## Outcome
