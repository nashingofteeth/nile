kind: ticket
status: done
area: atem
branch: fix/audit-interchange
parent:
blocked-by:

# Audit fixes: ATEM, OTIO, EDL and detection interchange edges

## Context

Audit pin `d74939b9` S18 findings:

- F18.1: `atem/dve.rs` only emits a hold key when the gap since the previous
  *sample* exceeds one frame; alternating changes to scale/position let the
  unchanged effect ramp from its old key instead of holding.
- F18.2: `resolve_source` drops `--media` path/basename fallback when the
  log-declared file path is absolute.
- F18.3: `bake_effect_spans` creates its temp directory as a plain `PathBuf`,
  so a render/probe/add error leaks `.stem.otio-media.tmp-*` and partial media.
- F18.4: a re-bake with no effect spans returns `temp_dir: None`; `publish`
  leaves a stale `.<stem>.otio-media/` directory behind.
- F18.5: `otio.rs` unconditionally percent-decodes `file://` URLs while
  Resolve export writes raw paths, breaking round-trip for literal `%XX` names.
- F18.6: `atem.rs` drops the first versionless single-camera header, refusing
  minimal single-camera logs as `NoHeader`.
- F18.7: an open-tail DVE overlay extends to fill media/manifest length rather
  than the open program tail, stretching the timeline and audio.
- F18.8: `detect-edits --append` accepts a conflicting `--fps` and reports the
  requested/source rate in the summary instead of the project grid.

## Acceptance

- [x] DVE overlay keys hold per-effect across alternating changes; open-tail
      DVE clips stop at the program end even when fill media is longer.
- [x] Absolute ATEM log paths resolve through `--media` basename fallback.
- [x] Failed bake renders clean temp media; effect-free rebakes remove stale
      baked media directories.
- [x] OTIO export/import round-trips raw `%XX` filenames while standard
      percent-encoded URLs still decode.
- [x] Minimal versionless first single-camera ATEM header parses.
- [x] `detect-edits --append` refuses conflicting explicit `--fps` and reports
      the project grid in its summary.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Fix each finding with guards in the existing unit/integration batteries
  (plus `behaviour_atem_edges.rs` for ATEM resolution/open-tail cases).
- Commit in logical slices, gate, review and close.

## Outcome

Completed on `fix/audit-interchange`, commits `47b1eec3`, `52ab02eb`, `3add5a56`, `b67fa563`, `f39a578a`:
- DVE overlay effects hold each effect independently across alternating
  updates; open-tail overlays stop at the clamped program tail, with
  manifest tails clamped to media except unrepresentable overflow tails still
  refusing; absolute declared log paths fall back to `--media` basename;
  minimal versionless first single-camera headers parse.
- OTIO carries raw and decoded file URL spellings, resolves remaps/direct
  files before pooled-basename fallback, and round-trips literal `%XX`
  filenames; bake temp directories clean up on render errors and effect-free
  rebakes remove stale media.
- `detect-edits --append` refuses conflicting explicit `--fps` and reports the
  project grid in summaries.
- Gate at `f39a578a`: 4,594 passed (3,668 default + 926 headless), 0 failed /
  0 ignored; rustdoc, budgets, standards, docs paths and release demo passed;
  local `shellcheck` unavailable. Review clean after F01.1/F01.2 fixes and
  overflow-refusal follow-up.

Deferred: none (S18 F18.1–F18.8 resolved).
