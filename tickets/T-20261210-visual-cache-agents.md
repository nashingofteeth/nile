kind: todo
status: proposed
area: analysis
branch:
parent:
blocked-by:

# A visual information cache agents can parse

## Context
`nile frames` already exports numbered stills plus `manifest.json`, and
analysis products exist, but there is no single agent-facing cache that names
the clip and source frame behind each image and how to refresh it. Still export
is not the gap; the note asks for the cache.

## Acceptance
- [ ] One manifest schema keys every image by clip and source frame, with a
  refresh command and a stale-entry test.
