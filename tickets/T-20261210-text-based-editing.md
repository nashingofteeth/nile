kind: ticket
status: active
area: annotations
branch: feat/text-based-editing
parent:
blocked-by: T-20261210-transcribe-ranges

# Text-based editing over transcripts

## Context
`nile transcribe` and the transcript cache exist (`docs/transcribe.md`), but
there is no text-based edit path: select transcript text and cut or keep the
mapped timeline range. The missing transcribe inputs are
`T-20261210-transcribe-ranges`.

## Plan
- Core mapping uses `TimeMap` for the target track and the transcript's asset:
  a word selection becomes exact source seconds, `TimeMap::inverse_range`
  maps source overlap to timeline spans, and clip speed/trim/offset come from
  the same spans as the playhead.
- `TranscriptEditPlan` builds `Action::ReplaceRange` actions (empty payload)
  in descending timeline order so one undo batch cuts mapped ranges without
  shifting earlier coordinates. `Cut` removes the selected words' ranges;
  `Keep` removes the unselected prefix/suffix word ranges.
- CLI: `nile transcript show|cut|keep` (1-based word labels from `show`),
  with `--track` and the shared guarded session/action path.
- TUI: `:transcript [HASH]` opens a word-select panel; `v` anchors, `d`
  cuts, `K` keeps, Enter seeks to the mapped range start.
- Rust concepts: extend `TimeMap` with the inverse range method (one
  time-map owner instead of ad-hoc source/time math), and keep decide/apply
  split between `plan_transcript_edit` and the existing action executor.

## Acceptance
- [ ] A transcript selection maps to the same timeline range the playhead and
  range actions use; a behaviour test proves the mapping.
