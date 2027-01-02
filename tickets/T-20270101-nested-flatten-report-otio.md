kind: ticket
status: active
area: sequences
branch: feat/nested-flatten-report-otio
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 4: report/CV mapping and OTIO output

## Context
Slice 2 made reports map nested spans through the flattened view with the real
child leaf clip/blend/text ids, but they still lack `(root nested segment,
child sequence, source clip)` provenance (leaf ids can collide across root and
child) and OTIO export still emits a lossy gap/strict refusal. Nested rendering
needs full output-frame provenance and a deliberate OTIO mapping decision.

## Acceptance
- [ ] Render reports record nested source provenance through the flatten origin
      map so CV checks/resolution map output frames to `(root nested segment,
      child sequence, source clip)` deterministically, including trimmed windows
      and recursive nesting.
- [ ] `nile show`/report summaries and sequence settings reflect nested spans
      consistently; TUI/report drift covered by tests.
- [ ] Decide and implement OTIO nested output: map nested segments to
      OTIO `Stack`/`Track` (with round-trip tests) or keep typed lossy refusal
      with explicit documented policy and tests.
- [ ] Docs/standards guards updated; focused/full suites and quick gate pass.

## Plan
Use flatten origins in render report metadata; extend report/proxy source
mapping; choose OTIO mapping after checking Resolve/read-back constraints.

## Outcome
