kind: ticket
status: done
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
- [x] A transcript selection maps to the same timeline range the playhead and
  range actions use; a behaviour test proves the mapping.

## Outcome
Branch `feat/text-based-editing`, commits `76f223d0`, `268cc9c6`, `0e7928aa`,
`a9e36218`, `08b83548` (plus this close). Core adds
`TimeMap::inverse_range` and `nle-core/src/transcript_edit.rs`: word
selection -> exact source span -> target-track timeline ranges through trim,
speed, offset, holes and repeated placements; `plan_transcript_edit` emits
`Action::ReplaceRange` actions (empty payload) from the end backwards as one
undo batch, with `Cut` removing selected ranges, `Keep` removing unselected
prefix/suffix ranges, and `focus` compacted past removed prefixes. CLI
`nile transcript show|cut|keep` uses 1-based word labels and the guarded
`Session::open`/`apply_actions`/`save_if` path; TUI `:transcript [HASH]`
opens a word-selection panel (`j`/`k`, `v`, `d`, `K`, Enter seek) and shares
`run_actions` persistence/playhead policy. `TranscriptEditError::user_message`
keeps 1-based track/word refusals identical across CLI and TUI.

Derived-range proof: `crates/nle-cli/tests/behaviour_transcript_edit.rs`
maps word 2 on a 2x offset clip to timeline `0.5..1`, proves the cut result is
byte-for-byte the same track segments and playhead as
`nile replace-range --at 0.5 --to 1 --segments [] --track 1`, and covers
keep/keep-last-word/refusals/unity undo; core mapping tests cover exact
rationals, split-clip merging, holes, repeated spans and keep focus; TUI tests
cover real `:transcript` entry, panel render, cut/keep/seek, empty transcript
keys and 1-based refusals. Docs: `docs/text-edit.md`, `docs/cli.md`, README,
`docs/pitfalls/annotations.md`, `PITFALLS.annotations.036` (+ required lock),
parity snapshots, PLAN backlog updated.

Review: `nile-review` found F01.1–F08.1 (Keep focus, `:transcript` mode
allowlist, empty transcript panic, 1-based CLI/TUI word/track messages, doc
drift); all fixed in `08b83548`. Gate on branch (full `scripts/check.sh`,
`CHECK_SKIP_INSTALL=1`): 4,725 passed, 0 failed, 0 ignored (3,779 default +
946 headless); clippy default+headless, rustdoc, release build/demo and
python suites pass; local shellcheck skipped (CI strict).

Residual: overlapping/duplicate transcript word spans are still permitted by
the transcript model and can make source-span selection/keep overlap; no
dedicated protocol mapping method (clients can use `analysis.get` plus
`action.apply` with the mapped `ReplaceRange`, or the CLI/TUI front-ends).

Friction: core errors carrying 0-based indices needed front-end translation
twice (track/word); centralizing `user_message` fixed it, and the `command_key`
panel-mode allowlist is an easy list to miss for a new `Mode` (caught by
review). The local toolchain is Rust 1.99.1 while CI is 1.101.0, so clippy
drift can still surface on CI.
