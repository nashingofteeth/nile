kind: ticket
status: active
area: tooling
branch: fix/audit-s05-transitions
parent:
blocked-by:

# Fix S05 transition retime refusal and guard-doc drift

## Context
The 2026-12-31 S05 audit of transitions found two issues:
- F05.1: `retime_outgoing_side` calls `timeline_offset_of` and
  `retime_incoming_side` calls `timeline_offset_of` plus raw
  `c.duration() - ...`; a hostile-but-validated rational past
  `retime_side_cuts` panics via `offset_of_source` expect (or raw `Ratio`
  subtraction) instead of returning a typed refusal.
- F05.2: `docs/pitfalls/transitions.md`'s guard list omits
  `crates/nle-core/src/edit/tests/matrix.rs` and
  `crates/nle-core/src/edit/tests/clip/delete.rs`, the actual guards for
  delete-a-side matrix `PITFALLS.transitions.008`–`.011`.

## Acceptance
- [ ] F05.1: transition retime side offset/cut math uses checked helpers and
      refuses hostile rationals with typed `EditError::TooLong` (no
      `timeline_offset_of` panic or raw `Ratio` subtraction in either side);
      normal retime semantics/tests stay unchanged, and
      `retime_transition_refuses_a_hostile_denominator_instead_of_panicking`
      reproduces and pins the hostile validated fixture.
- [ ] F05.2: `docs/pitfalls/transitions.md` guard list names the delete matrix
      and clip delete test files within the doc budget; docs paths,
      standards, tickets and diff checks pass.
- [ ] Focused core tests, `nle-core` lib tests, clippy/fmt/line/complexity/
      doc/standards/tickets/diff checks pass; quick gate left to the primary
      session after merge.

## Plan
- Replace outgoing/incoming side timeline-offset arithmetic with checked
  source-offset helpers mapped to `TooLong(MAX_TIMELINE_SECONDS)`.
- Add the hostile-denominator rational guard in `edit/tests/rational.rs`.
- Add the two guard files to the transitions pitfalls guard list and pin the
  list with a maintenance contract test.
- Run focused and full automated checks, then close the ticket.

## Outcome
Pending.
