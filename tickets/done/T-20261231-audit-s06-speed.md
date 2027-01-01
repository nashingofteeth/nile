kind: ticket
status: done
area: tooling
branch: fix/audit-s06-speed

# Audit S06: speed boundary helpers and key docs

## Context

The fresh 2026-12-31 audit found TUI extend planning bypassing the checked
source↔timeline helper, transition-side rates and source-span crossings
duplicated across edit/action/OTIO code, and `SetSpeed` docs naming the wrong
TUI key (`R` reloads; `r` retimes).

## Acceptance
- [x] Extend planning uses `checked_offset_of_source` instead of raw
      `checked_div(source, speed)` and is guarded.
- [x] Transition-side rates use `TransitionSource::checked_rate`; timeline→
      source spans use the shared `checked_source_span` helper across edit,
      linked-audio and OTIO code, with a source guard.
- [x] `Action::SetSpeed` and `docs/history.md` name the `r` speed key.
- [x] Core/CLI focused suites, clippy, rustdoc, fmt, budgets, standards,
      tickets and diff pass; quick gate 5,146 passed.

## Plan

Add `checked_source_span(timeline, speed)` in `timeline/model.rs`; route
`edit/util.rs` and all linked-audio/OTIO call sites through it; use
`TransitionSource::checked_rate` in speed/delete/clamp; route `plan.rs`
through `checked_offset_of_source`; fix key docs; add source scan guards.

## Outcome

- `crates/nle-core/src/timeline/model.rs`: public `checked_source_span`;
  re-exported from `timeline`, used by `edit/util.rs`, `speed_audio.rs`,
  `blend_audio.rs`, `speed.rs`, `otio.rs`, `transitions.rs`, `trim/blend.rs`,
  `otio_export.rs` and `timeline/model.rs` (clip_position rate).
- `crates/nle-core/src/edit/{speed.rs,clamp.rs,clip/delete.rs}`: transition
  side rates use `checked_rate`; new
  `edit::tests::rational::speed_crossings_route_through_the_named_helpers`
  pins the source-level invariant.
- `crates/nle-cli/src/tui/keys/extend/plan.rs`: uses
  `checked_offset_of_source(zero, ...)`; new
  `tui::tests::extend::extend_plan_crosses_the_source_boundary_through_the_checked_helper`.
- `crates/nle-core/src/action/mod.rs` and `docs/history.md`: `r` speed key.
- Review follow-up: swept remaining raw transition-rate/span crossings in
  `transitions.rs`, `trim/blend.rs`, `otio_export.rs` and `model.rs`, and
  extended the source guard to scan them.
- Verification: `nle-core --lib` 1,147 passed; cased extend guard passed;
  clippy (all targets `-D warnings`), rustdoc, fmt, line/complexity/doc
  budgets, standards (434 rules), boundaries, tickets and diff pass.
- Quick gate (`scripts/check.sh --quick`): 5,146 passed, 0 failed, 0 ignored.
