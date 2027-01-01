kind: ticket
status: active
area: tooling
branch: fix/audit-s01-session
parent:
blocked-by:

# Fix S01 session boundary, track transitions, slicing and transition query

## Context
The 2026-12-31 S01 audit found five session/model coupling and safety issues:
- F01.1: `session_boundary.rs` checks a fixed forbidden-string list and misses
  direct `nle_core::action::run_action` or raw edit ops; `cmd/project/add.rs`
  calls `nle_core::action::run_action` directly for its preflight clone, and
  the guard has no self-test proving a mutated fixture is caught.
- F01.2: `tui/keys/extend/plan.rs` used raw `checked_div(source, speed)` —
  already fixed on main `51b602b7` by S06 (`T-20261231-audit-s06-speed`): the
  plan uses `checked_offset_of_source` and
  `extend_plan_crosses_the_source_boundary_through_the_checked_helper`.
- F01.3: `edit::add_transition`/`edit::transition_at` take an explicit track
  with plain names, unlike AGENTS.15's plain-wraps-first-video-track rule;
  `edit/tests/tracks.rs` only guards trim/split/delete.
- F01.4: `Timeline::slice_range` uses panicking `source_time`/`Segment::duration`
  and unchecked `+`/`-` arithmetic despite its `Result` API; chunked export in
  `cmd/schedule/run.rs` calls it on potentially hostile validated rationals.
- F01.5: `tui/keys/fx/transition.rs` calls `edit::transition_at` directly from
  the TUI frontend rather than through the session/model query surface.

## Acceptance
- [ ] F01.1: `session_boundary.rs` scans all production nle-cli source
      (including session with explicit allowed-frontend rationale) for direct
      `action::run_action`, raw `Document`/`EditOp` apply, `.edit`/`.edit_actions`,
      and non-allowlisted `edit::` items; `add.rs` preflight routes through a
      session helper; mutated-fixture tests prove direct `run_action`,
      `Document::apply` and an edit op are caught.
- [ ] F01.2: Verified fixed by main `51b602b7`/S06 (`plan.rs` uses
      `checked_offset_of_source`, guard test exists); no duplicate change.
- [ ] F01.3: `add_transition_on`/`transition_at_on` take the explicit track and
      plain `add_transition`/`transition_at` wrap the first video track; all
      callers updated; `edit/tests/tracks.rs` guards transition track targeting
      and stale tracks; `AGENTS.15` registry points at the guard; `AGENTS.md`
      untouched.
- [ ] F01.4: `slice_range` does all boundary/duration/source arithmetic with
      checked helpers and returns `TimelineError::Corrupt` instead of panicking;
      `slice_range_refuses_hostile_rationals_instead_of_panicking` (and a
      schedule caller guard) pin it; normal slicing/chunk behavior unchanged.
- [ ] F01.5: TUI transition target query goes through the session layer
      (`Session::transition_at`), no production direct `edit::` query in TUI;
      boundary guard forbids non-allowlisted `edit::` access; call sites and
      tests updated.
- [ ] Focused and full core/CLI suites, clippy, rustdoc, fmt, line/complexity/
      doc budgets, standards, boundaries, tickets, docs-paths and diff pass;
      quick gate left to the primary session after merge.

## Plan
- Add session preflight/query helpers; route `add`/`:add` and the TUI
  transition menu through them; move the test-only trim shim into TUI tests.
- Refactor the boundary guard into a reusable scanner with comment stripping,
  explicit allowlists and mutated-fixture tests.
- Rename transition APIs to `_on`, add plain first-video wrappers, update all
  workspace callers and add the track-targeting/stale-track guard test.
- Convert `slice_range` arithmetic to checked helpers and add hostile-rational
  tests in core and schedule.
- Run focused tests, full core/CLI suites and all non-quick-gate checks, then
  close the ticket to `tickets/done/`.

## Outcome
Pending.
