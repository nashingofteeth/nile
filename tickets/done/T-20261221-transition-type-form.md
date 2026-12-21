kind: ticket
status: done
area: transitions
branch: feat/transition-type-form
parent:
blocked-by:

# Change transition type from the TUI transition menu

## Context

Transitions have three kinds (`Dissolve`, `FadeBlack`, `Dip { color }`), but
the TUI only creates dissolve with `X`/`xx`. Inside a blend, `x`/`X` opens a
frames-only form and `r` opens the `:transition --percent` command prompt;
changing kind/color requires deleting the blend and re-adding it with
`:transition fade|dip`. The model action also keeps an existing blend's kind
on retime, so there is no first-class edit for changing type in place.

Make the transition menu edit type and color alongside length/rate, applying
all changes atomically and using the same action/model path as CLI/`:cmd`.

## Decisions

- Keep the three existing kinds; no new transition shapes.
- The blend's `TransitionKind` (including a dip color) is editable in place
  without deleting the blend; sides, rates, effects, owners and transition id
  are preserved, and the edit is one undo entry.
- Retiming with no explicit kind keeps the current kind. Adding a new blend
  with no kind still defaults to `dissolve`. Explicit kind changes the existing
  blend; explicit length/rate edits its duration. A kind-only change keeps the
  current duration; adding without a length keeps the 12-frame default.
- The TUI form is the single transition menu for type, dip color, frames and
  rate percent. Existing `x`/`X` and `r` entry points open it; `r` focuses the
  rate row. `Tab`/`↑`/`↓` move rows, `←`/`→` or `t` cycle type, and the
  focused text field accepts digits/hex; `Ctrl-u` clears it, Enter applies,
  Esc cancels. Invalid/conflicting values keep the form open and change
  nothing.
- Dip color accepts `white`, `black` or `#rrggbb`, defaults to `white` when
  switching to dip, and prefills the current color when editing a dip.
- No project/history schema bump is expected because `TransitionKind` already
  exists; protocol/action wire/parity updates must preserve existing payloads
  where possible (record any required compatibility note).

## Plan

- Core edit/action (`crates/nle-core/src/edit/transitions.rs`,
  `action/run/transition.rs`): add an in-place kind change batch that
  preserves transition id/sides/rates/owners and combines with a retime in one
  `History` entry; keep `Project::invariants` green. Distinguish an explicit
  kind change from retime-only, and omitted length from a requested length
  (without resetting a blend's duration on a kind-only change).
- Parser/CLI/wire (`action/parse/transition.rs`, `action/mod.rs`): shared
  `transition` grammar accepts `dissolve|fade|dip [--color C] [len flags]` on
  an existing blend with the same semantics; explicit kind changes, omitted
  kind retimes only, new blends default to dissolve. Update action sample,
  wire goldens, CLI help/`:cmd` usage and parity snapshots.
- TUI (`tui/state.rs`, `tui/keys/fx.rs`, `tui/panels/fx.rs`,
  `tui/keys/mod.rs`): extend `TransitionForm` with kind/color/frames/rate
  fields and focus/key handling; render the type/color rows plus length/rate
  with current values; apply one `Action::Transition`; keep `r` opening the
  same form focused on rate. Update hints.
- Tests: core edit/action tests for kind change, kind+length in one undo,
  undo/redo, preserved id/sides/rates/owner/effects, invariants, omitted-kind
  retime preserving kind, kind-only preserving length, dip color round-trip,
  parser/wire/parity; TUI `transition_form.rs`, key/render tests for cycling
  type, dip color editing, rate/frames conflict refusal, no-op unchanged,
  refusal keeping the form open and playhead stable; CLI/`:transition` smoke.
- Docs: `README.md`, `docs/cli.md`, `docs/pitfalls/transitions.md` explain the
  unified menu, controls and CLI kind-change semantics.
- Full gate and review; no release/version bump in this slice unless the
  action-wire compatibility check requires one.

## Acceptance

- [x] Core can change an existing transition's kind (and dip color) in place,
      with or without a simultaneous length/rate change, as one undo entry
      preserving id, sides, rates, effects and owners; invariants and
      undo/redo round-trip pass.
- [x] Existing kind is preserved by retime-only operations (CLI and TUI);
      explicit kind changes it; kind-only keeps duration; adding with omitted
      kind/length still defaults to dissolve/12 frames; invalid dip colors are
      refused before mutation.
- [x] `Action::Transition`/`:transition`/CLI/`:cmd` share the semantics and
      wire/parity tests cover the shape (compatibility note recorded if any).
- [x] The TUI transition menu opened on a blend edits kind, dip color, frames
      and rate percent in place, with documented controls, hints, render and
      key tests; no delete/re-add is needed and errors keep the form open.
- [x] Docs are updated and full `scripts/check.sh` passes with review findings
      fixed.

## Outcome

Implemented on `feat/transition-type-form` (2026-12-21). Core adds
`edit_transition_on` (kind and/or length in one batch) with
`set_transition_kind_on` / `retime_transition_on` wrappers; kind-only preserves
the id, duration, sides, rates, effects and owners and works on
transition-only spans. `Action::Transition` now carries optional `kind` and
`len`: explicit kind changes an existing blend, omitted kind/length keeps its
values, and a new blend defaults to dissolve/12 frames. Wire compatibility:
old JSON payloads with explicit `kind`/`len` decode and re-serialize
unchanged; omitted fields serialize absent (`skip_serializing_if`). No
project/history schema bump.

The TUI transition menu edits type, dip color, frames and rate percent in
place (`x`/`X` open on frames, `r` opens on rate; Tab/arrows move rows,
Left/Right or `t` cycle type, color accepts white/black/#rrggbb with white
default and current-color prefill, Ctrl-u clears, Enter applies one action,
Esc cancels). Invalid colors and frames+rate conflict keep the form open with
playhead/model unchanged. Review fixes kept the playhead on kind-only edits and
made `t` cycle from the dip-color row unless it completes a named color
(`white`/`black`). CLI help parity snapshots were recaptured. Tests:
`edit::tests::blend_kind`, `action::tests::run::transition`,
`action::tests::wire`, `crates/nle-cli/tests/behaviour_preview.rs`
(`a_transition_kind_edits_in_place_and_keeps_length`), and TUI
`transition_form`/render tests.
