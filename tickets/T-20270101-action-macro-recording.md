kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Recordable action macros

## Context
Every edit is an `Action` executed by `run_action` and shared by keys, `:cmd`,
CLI and serve (`AGENTS.md`, action catalog). Users repeat small sequences
(import-and-trim, lower-third setup, markers + range export) but there is no
way to record or replay a named sequence of actions. Macros must not become a
second edit path: they replay catalog actions and stay undoable.

## Acceptance
- [ ] `nile macro record NAME` / `stop` (or a documented TUI mode binding),
      `nile macro run NAME [--arg K=V]`, `list`, `show`,
      `rm` store validated macro definitions (versioned, named with slug rules,
      in project or `.nile` state as decided) and replay through the same
      `Action` catalog/`run_action` path, never raw model mutation.
- [ ] Supported action parameters with placeholders/args (`$clip`, `$at`,
      etc.) resolve through existing parsing/validation; unresolved or invalid
      substitutions produce typed refusals before any partial application.
- [ ] Replay groups into one undo entry (or documented per-action mode) and
      preserves playhead/anchor rules; session-only/non-catalog UI state is
      not recorded. A failed mid-replay action rolls back the grouped undo
      entry per existing commit-batch semantics.
- [ ] Replay reaches no new authority: same CAS/save path, same serve/TUI
      session boundary, same validation on load; macros cannot spawn ffmpeg or
      bypass action validation (hostile fixture tests).
- [ ] Tests: macro parse/serialize/validate unit tests, action replay tests
      asserting equivalence to manual actions, CLI/TUI behaviour tests,
      protocol exposure documented if any; README `:` command list and help
      updated with parity checks.

## Plan
- Record at the TUI/CLI dispatch layer where `Action` values are already
  known, not by scraping raw keys; `:cmd` lines are an alternate textual
  source if a simpler serialization is preferred.
- Store macros as a small versioned file with schema refusal on mismatch
  (no silent migration), matching repo compatibility policy.
- Rust concept to teach: serializing an enum of validated actions and
  replaying it through the same `run_action` interpreter (one path, two
  front-ends).

## Outcome
