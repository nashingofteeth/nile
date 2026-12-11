kind: todo
status: done
area: analysis
branch: feat/visual-cache
parent:
blocked-by:

# A visual information cache agents can parse

## Context
`nile frames` already exports numbered stills plus `manifest.json`, and
analysis products exist, but there is no single agent-facing cache that names
the clip and source frame behind each image and how to refresh it. Still export
is not the gap; the note asks for the cache.

## Plan
Extend `nile frames` with `--clip N` (sample the clip's whole source span,
not its timeline duration) and `--cache` (write under
`.nile/<project-id>/cache/visual/seq-N-clip-N/`), plus `--refresh` to
discard that entry. Manifest v2 adds an optional `clip` block and per-frame
`source_frame`, `timeline_frame` and `timeline_time`; the existing
`--asset`/`--file` path keeps the same fields without a clip. Re-running is
the refresh: the manifest is authoritative and stale `frame_*.ppm` files are
pruned. A behaviour test changes the clip/window spec and asserts old stills
and manifest rows are gone.

## Acceptance
- [x] One manifest schema keys every image by clip and source frame, with a
  refresh command and a stale-entry test.

## Outcome
Landed in `a02ae47e..ce919a60` (feature commit). `nile frames --clip N
--cache` writes a manifest v2 under `.nile/<project>/cache/visual/seq-N-clip-N/`
with one row per still: clip id, source frame, timeline frame and exact source
time. `--refresh` discards the entry; a re-run prunes stills the manifest
drops. The asset/file path keeps the same schema without a clip.
