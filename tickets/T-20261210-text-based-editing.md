kind: todo
status: proposed
area: annotations
branch:
parent:
blocked-by: T-20261210-transcribe-ranges

# Text-based editing over transcripts

## Context
`nile transcribe` and the transcript cache exist (`docs/transcribe.md`), but
there is no text-based edit path: select transcript text and cut or keep the
mapped timeline range. The missing transcribe inputs are
`T-20261210-transcribe-ranges`.

## Acceptance
- [ ] A transcript selection maps to the same timeline range the playhead and
  range actions use; a behaviour test proves the mapping.
