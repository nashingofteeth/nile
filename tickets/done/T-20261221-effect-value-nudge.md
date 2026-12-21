kind: ticket
status: done
area: crop-keyframes
branch: feat/effect-value-nudge
parent:
blocked-by:

# Nudge effect values with keybinds

## Context

Effect forms and effect-key forms are text-entry only: changing an applied
value means opening the form, typing the new number and pressing Enter. Make
numeric effect values adjustable directly from the keyboard, with live model
updates while the form stays open. This is separate from the transition-menu
ticket (`T-20261221-transition-type-form`).

## Decisions (approved 2026-12-21)

1. **Control shape:** `←` decrements and `→` increments the focused numeric
   field; `Shift+←/→` or `Ctrl+←/→` use the coarse step. `Tab`/`↑`/`↓`
   continue moving focus; `Enter` applies remaining typed fields and closes;
   `Esc` closes without reverting live changes. `-`, `+` and digits keep their
   normal text behavior (negative values are typed with `-`).
2. **Steps:**
   - `eq` brightness, contrast, saturation: small `0.05`, coarse `0.25`
   - `eq` temperature: small `100 K`, coarse `1000 K`
   - `eq` tint, highlights, shadows: small `0.05`, coarse `0.25`
   - crop/scale/offset percentage fields: small `1%`, coarse `10%`
   - effect-key `time s`: small `1 frame`, coarse `1 s`
3. **Apply live:** nudges on an existing effect or keyframe update the model
   immediately through the shared `Action::AddEffect`/action path (no Enter
   needed), refreshing the monitor/proxy as a normal edit. The form/key form
   stays open with the same focus and updated value; each keypress is one undo
   entry (holding a key may create several), and a no-op at a bound records no
   history. New-effect/new-key forms have no target row yet, so their
   Left/Right nudges adjust the staged value until Enter creates the row.
4. Numeric fields only; path fields ignore Left/Right. Values clamp to their
   model bounds (via the shared `effect_from_args` rules), format without
   float noise, and scale's aspect lock mirrors the other axis while nudging.

## Plan

- Add typed nudge metadata or a pure helper for `FxField`/effect forms:
  field-specific small/coarse steps, model min/max, parse effective value,
  clamp, clean formatting, and no-op detection.
- Wire Left/Right and Shift/Ctrl in `fx_form_key` (`tui/keys/fx.rs`), sharing
  the helper with keyframe forms (`tui/keys/crop_keys/form.rs`) and leaving
  key-list Left/Right frame moves untouched.
- Live apply for existing effect/key forms: build/validate the current effect,
  call the shared action path, update field `previous`/values and scale lock,
  preserve form/key focus; add-form nudges remain staged. Keep `Ctrl-u`,
  Backspace, jump keys and Enter/Esc behavior coherent.
- Hints/render: show `←/→ nudge · shift ctrl coarse · tab field · enter apply
  · esc close` (wrapped within the existing info-panel ceilings); update
  render tests and the effects/key-form help text.
- Docs: `README.md`, `docs/cli.md`, `docs/pitfalls/crop-keyframes.md`.
- Tests: pure nudge/clamp/format tests for every field family; TUI tests for
  each effect kind (including aspect lock, temperature bounds, no-op at bound,
  coarse modifiers, negative text input, live undo/redo, form staying open);
  keyframe form time/parameter nudge tests; add-form staged behavior; hints and
  render tests; full `scripts/check.sh` and review.
- No project/history/protocol version bump is expected; the transition form
  may reuse the helper in its own ticket.

## Acceptance

- [x] `←`/`→` nudge the focused numeric effect/keyframe field by the approved
      small step; Shift/Ctrl uses the approved coarse step; focus keys and
      typed text (including `-`) behave as before.
- [x] Existing effect and keyframe forms apply nudges live through the shared
      action path, stay open/focused, update the monitor/proxy, format cleanly,
      clamp at bounds, honor scale aspect lock, and produce one undo entry per
      effective nudge (no entry at a bound); Enter/Esc semantics match above.
- [x] New-effect/new-key forms keep staged nudges until Enter; path fields
      ignore Left/Right.
- [x] Tests, hints/render checks and docs are updated; full gate passes and
      review findings are fixed.

## Outcome

Implemented on `feat/effect-value-nudge` (2026-12-21). Numeric effect and
effect-key fields expose `Nudge` metadata; pure `nudge_param` computes
clamped, cleanly formatted updates for crop, scale (aspect-locked), offset,
eq (including temperature) and key time, with `←`/`→` and Shift/Ctrl coarse
steps in the shared form handler. Existing effect and key forms apply live via
`Action::AddEffect` with one undo entry per effective press (no entry at a
bound) while staying open/focused; new forms stage until Enter. Existing and
staged new crop-key height nudges keep the nudged value; typed geometry still
snaps to rungs. Hints and docs list the controls and the typed-vs-nudged
crop-key height rule. Review fixes tracked nudge-origin on fields so staged
new-key height nudges survive Enter. Tests: `tui::tests::fx_nudge` and
`tui::tests::fx_nudge_keys` (22 tests).
