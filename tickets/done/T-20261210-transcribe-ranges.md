kind: ticket
status: done          # proposed | active | blocked | review | done | dropped
area: annotations
branch: feat/transcribe-ranges               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Finish the transcribe inputs

## Context
`transcribe` still needs `--audio-group`, the CLI `--ranges` grammar and a
serve/job variant. The range grammar is the action catalog's; do not fork it.

## Acceptance
- [x] `nile transcribe --audio-group <id>` selects the group on a fixture
  project and refuses an unknown id.
- [x] `--ranges` parses the same grammar as the action catalog, with a CLI test
  for acceptance and refusal.
- [x] The serve/job request carries the same fields; a protocol wire test pins
  it.

## Outcome
`11ff61a8` adds `--audio-group ID` (parts trimmed to their file windows,
delayed to their group starts, summed into one 16 kHz WAV with gap silence; an
unknown/empty/audio-less group refuses before ffmpeg or Python) and `--ranges`
through `nile_core::action::parse_time_ranges`, the action catalog's time
parser (`START:END`, `START..END` for `mm:ss` ends). Range/group identity joins
the sidecar cache key, and the normalized list is passed to
`transcribe.py --ranges`.

`e0028d5b` adds the additive `transcribe` serve request with the same fields
and a `{transcript, turns?}` reply. The server validates under the handler lock
and runs the shared `run_transcribe` body outside it; relative
`audio`/`diarization_out` paths are invalid params. `PROTOCOL_VERSION` stays 5
and existing call entries keep their order, so `fix/derive-preset-pin` merges
first without a reorder.

Tests: `behaviour_transcribe` covers group selection, the unknown-group
refusal, forwarded/normalized ranges and malformed/reversed refusals;
`serve_transcribe.rs` drives a fake sidecar through `nile serve --stdio`;
`wire_call` pins the golden request/reply; the core parser has a unit test.

Residual: turns are still shape-validated but not duration-bounded (unchanged).
The `transcribe` method is synchronous (job-like, outside the handler lock)
rather than a durable `job.*` record; the render job queue remains export-only.
