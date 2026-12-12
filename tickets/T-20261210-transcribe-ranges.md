kind: ticket
status: active        # proposed | active | blocked | review | done | dropped
area: annotations
branch: feat/transcribe-ranges               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Finish the transcribe inputs

## Context
`transcribe` still needs `--audio-group`, the CLI `--ranges` grammar and a
serve/job variant. The range grammar is the action catalog's; do not fork it.

## Acceptance
- [ ] `nile transcribe --audio-group <id>` selects the group on a fixture
  project and refuses an unknown id.
- [ ] `--ranges` parses the same grammar as the action catalog, with a CLI test
  for acceptance and refusal.
- [ ] The serve/job request carries the same fields; a protocol wire test pins
  it.
