kind: ticket
status: done
area: crop-keyframes
branch: feat/clip-review-packets
parent:
blocked-by:

# Timestamped contact sheets and exact column times for LLM review

## Context

The live angle judge receives a contact sheet and a prompt that only says the
columns are evenly spaced from the clip start; it cannot cite a timestamp
reliably or verify which cell corresponds to a spoken beat.  The clipgen
precision work needs visual-review packets that carry their own clock.
Stamp column labels onto the sheet on the nile side (no ffmpeg drawtext
dependency) and give the judge prompt the exact column times from the same
`--judge-columns N` value used to build the sheet.

## Acceptance

- [x] `cargo test -p nile sheet` / `cargo test -p nile behaviour_sheet` covers the
  `--timestamps` overlay on a PPM sheet and leaves the unlabelled sheet
  unchanged.
- [x] `cargo test -p clip-expert judge_live` proves the prompt lists each column's
  exact clip-relative time and defaults to three columns; CLI parsing accepts
  `--judge-columns`.

## Plan

1. Add `--timestamps` to `nile sheet`: draw a tiny built-in bitmap label
   (`0.0s`, `3.8s`, …) in each cell's top-left corner on the composed RGB
   buffer before encoding; validate columns/time labels and keep existing
   sheets byte-identical when the flag is absent.
2. Add `JudgeOptions`/`SelectOptions` `judge_columns` (CLI `--judge-columns`,
   default 3), pass it through plan/propose/run; `judge_prompt` names the
   exact times `duration * column / columns`, matching `nile sheet`.
3. Docs/help and tests: sheet overlay test, prompt column-time test, CLI
   parse; run focused tests then the full gate.

## Outcome

`223c3c7d` `feat(clip): timestamp review sheets and name exact column times`

- `nile sheet --timestamps` draws `0.0s`, `duration * c / columns` labels in
  each cell's top-left corner with a small built-in 5x7 bitmap font and black
  backing; no ffmpeg drawtext dependency. Unlabelled sheets stay byte-identical.
  The flag is registered in shared `BOOL_FLAGS`, CLI help snapshots updated,
  and unit + behaviour tests cover labels and untouched picture pixels.
- `clipgen` adds `--judge-columns N` (default 3, `SelectOptions::judge_columns`)
  and rejects 0; the live judge prompt now prints the exact clip-relative
  column times `[0.0s, 3.3s, 6.7s]` matching `nile sheet`'s formula.
- Docs (`docs/cli.md`, `docs/experts/clip.md`) describe the timestamped sheet
  and matching `--judge-columns`; CLI help test covers the new flag.

Verified `CHECK_SKIP_INSTALL=1 scripts/check.sh`: **3,971 passed, 0 failed**
(3,185 default / 786 headless); clippy, rustdoc, line/complexity budgets,
docs paths, version and ticket gates green.
Residual: the expert still does not build the sheet itself (ffmpeg remains
outside experts); the operator passes matching `--columns` and
`--judge-columns` values.
