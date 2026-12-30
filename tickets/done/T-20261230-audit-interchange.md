kind: ticket
status: done
area: otio
branch: fix/audit-interchange
parent:
blocked-by:

# Fix interchange, ATEM, OTIO, EDL and detect edge cases

## Context
The 2026-12-30 audit found raw/decoded OTIO spellings collapsing to one asset
(S18 F18.1), ATEM sources without `_index_` all mapping to the last index
(S18 F18.2), an invalid available-range start rate ignored when duration rate
was valid (S18 F18.3), track sync/clip links silently dropped by OTIO export
(S18 F18.4), an ambiguous exact EDL filename falling through to fuzzy
(S18 F18.5), stale OTIO lossy docs (S18 F18.6), and unpaired detect-edits
append/track/force flags (S18 F18.7).

## Acceptance
- [x] OTIO import keys clips by `(raw_path, path)` and `otio::build_resolved`
      keeps raw and decoded spellings distinct; `build` keeps its old closure
      API.
- [x] ATEM header source maps use the list position when `_index_` is absent,
      so each part keeps its own file map.
- [x] OTIO parse refuses a declared invalid `available_range.start_time` rate
      even when duration has a valid rate.
- [x] OTIO export reports `TrackSync` and `Link` lossy features and strict
      export refuses them.
- [x] EDL matching stops at the first non-empty tier and refuses ambiguity
      without descending to fuzzy.
- [x] OTIO/EDL/ATEM/detect docs updated; detect-edits `--track` requires
      `--append` and `--append` conflicts with `--force` in clap and the work
      function.
- [x] Unit/CLI guards and quick gate pass.

## Plan
- Add `otio::build_resolved`, clip-key maps in import, ATEM positional index,
  start-rate validation, lossy variants and checks, tiered matching early
  return, and clap/work flag validation; update docs/PLAN/ticket.

## Outcome
- Branch `fix/audit-interchange`, commit range `8281e595..HEAD`; review
  follow-ups `25e42c56` (legal non-base sync state in OTIO lossy test),
  `651c7860` (detect work-function flag unit guard, corrected pitfall
  citation and contract test), and `c8f45f95` (ATEM unindexed partial
  re-declaration keeps existing sources; contract test cites a detect test
  symbol).
- `otio::build_resolved` + clip `(raw_path, path)` keys in import;
  `ATEM` source/header fallback uses list position; `media_reference` checks
  both start and duration declared rates; `otio_export` adds `TrackSync` and
  `Link` lossy kinds; `match_asset` stops at the first non-empty tier;
  `detect-edits` clap attributes and `validate_detect_args` enforce append
  pairing and force conflict.
- Tests: core ATEM header file map, ATEM unindexed partial re-declaration,
  OTIO bad available start rate, OTIO raw/decoded `build_resolved`, OTIO
  export typed lossy/strict; CLI OTIO raw/decoded round-trip, ATEM
  missing-index import, ambiguous exact import match, detect-edits flag
  refusal plus direct `detect_edits_work` unit refusal and pitfall-guard
  contract.
- Quick gate (`scripts/check.sh --quick`): 4,943 passed, 0 failed, 0 ignored
  on the branch after review follow-ups `25e42c56` and `651c7860` (4,941
  before them); this review-fix commit adds one ATEM test and the primary
  reruns the gate.
