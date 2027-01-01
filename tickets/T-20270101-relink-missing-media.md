kind: ticket
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Relink moved or missing media

## Context
The project embeds ffprobe reports and media paths; assets are addressed by id
with usage checks across sequences. Moving a shoot folder breaks every path
and there is no relink command, so the only recovery is re-importing and
losing trims/effects. Offline cache/analysis products already handle missing
sources by going stale; the project model has no notion of offline-but-valid
media.

## Acceptance
- [ ] `nile relink --from OLD_DIR --to NEW_DIR [--dry-run]` rewrites matching
      asset paths atomically (path prefix/relative resolution as documented,
      `~` expansion, unicode/space/`#` paths), validates every candidate
      against the stored probe report (duration/stream shape/fingerprint
      where available) and saves once with rollback on failure; `--dry-run`
      prints matches and writes nothing.
- [ ] `nile relink --auto DIR` and/or `--missing` searches for a candidate by
      basename, duration, size/fingerprint, accepting only a unique match;
      zero or multiple candidates are typed refusals listing them, never a
      guess.
- [ ] Missing-media state is explicit and readable: a missing asset produces
      a documented offline status in `show`/TUI (no panic, no silent clamp),
      edits that do not require decoding still validate, and export/proxy
      refuse with the asset id and path. Cache invalidates by path/signature
      as today.
- [ ] Relink is one atomic project write (no silent migration); ids, clips
      and annotations referencing the asset are unchanged and guarded by
      tests. History/sidecar semantics are documented (whether relink is
      undoable).
- [ ] Tests: path-matching unit tests, project rewrite/validate tests,
      `behaviour_relink` CLI tests including ambiguous/missing/hostile path
      cases; docs and `scripts/docs-paths.sh` green.

## Plan
- Decide offline semantics first: a separate `MediaStatus`/offline field vs a
  missing-path error classification. Prefer representing missing media
  explicitly so validation cannot accidentally rewrite spans.
- Keep matching pure in `nle-core`; filesystem probing/stat stays in
  `nle-store`/`nle-cli`.
- Rust concept to teach: making "asset exists on disk" a distinct state from
  "asset is valid in the model", and why atomic paired writes matter.

## Outcome
