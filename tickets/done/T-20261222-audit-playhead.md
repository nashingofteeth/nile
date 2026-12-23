kind: ticket
status: done
area: playhead
branch: fix/audit-playhead
parent:
blocked-by:

# Audit fixes: extend undo cursor and non-media playhead anchors

## Context

Audit pin `d74939b9` S12 playhead findings:

- F12.1: `Action::Extend` in `crates/nle-core/src/action/run/mod.rs` always passes `edge_pos` as the history undo position, ignoring the caller's `from`; CLI/serve extend undo therefore restore the armed edge instead of the stored/pre-edit cursor. (TUI extend mode already passes `edge_pos` as `from`.)
- F12.2: `anchor_survives` in `crates/nle-cli/src/session/playhead.rs` only matches `Segment::Gap`, but `edit_anchor` maps `Segment::Text` (and `Adjustment`) to a `GapAnchor`; a surviving text moved by a ripple is treated as removed and the playhead jumps to its stale start.
- F12.3: `reanchor` returns `playhead` before its clamp when the anchor is `None`, so `land` returns an unclamped position for no-anchor media actions despite its contract.
- Deferred from the audit: `gap_ending_at` also omits text/adjustment segments ending at the timeline end.

## Acceptance

- [x] CLI extend undo restores the stored cursor (and TUI extend mode still restores the armed edge); serve extend uses its `from`/cursor.
- [x] A surviving text (and adjustment) anchor moved by a ripple keeps the playhead; a deleted text falls back to its seam; trailing text/adjustment anchors resolve at the timeline end.
- [x] `reanchor`/`land` clamp when the anchor is absent.
- [x] Playhead pitfall/registry wording and guard citations reflect non-media anchors and extend undo.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Pass `from` to `apply_synced` for `Action::Extend` and add CLI/serve guards.
- Replace `GapAnchor.transition` with an explicit segment identity enum (`Text`/`Adjustment`/`Transition`) so survival matches the right segment kind; include text/adjustment in the ending-segment lookup.
- Clamp the no-anchor return in `reanchor`; add a unit guard through `land`.
- Update playhead docs/registry and run focused tests, clippy and the full gate, then review and close.

## Outcome

Completed on `fix/audit-playhead`, commits `8abb33b5..fd907586`:
- `Action::Extend` records the caller's `from` in history (TUI extend mode
  still passes the armed edge; CLI/serve restore their stored/request cursor);
- `GapAnchor` carries an explicit `AnchoredSegment` identity
  (`Text`/`Adjustment`/`Transition`), so moved text/adjustment anchors keep
  the playhead, deleted ones fall back to the seam even under another
  non-media segment, and trailing text/adjustment anchors resolve at the end;
- `reanchor` clamps its no-anchor return to `last_frame`;
- playhead pitfall and `PITFALLS.playhead.003/.006/.007` registry wording and
  guard citations updated.

Full gate at `fd907586`: 4544 passed (3632 default + 912 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Final review clean
after F01.1 (identified anchor under another non-media segment).
