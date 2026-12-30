kind: ticket
status: active
area: transitions
branch: fix/blend-edge-insert
parent:
blocked-by:

# Insert at a black-sided blend far edge

## Context
Review of `T-20261228-unlinked-multicam-speed` found a pre-existing panic:
adding a clip at the far edge of a clip-to-black fade hits the debug
invariant assert (`transition side b is black beside clip #...`) in
`edit/history/apply.rs` instead of moving the blend or returning a typed
refusal. Clip-to-clip far-edge inserts already move the blend with the
incoming clip (`edit/clip/insert.rs`).

## Acceptance
- [x] Adding/inserting a clip or segment at a clip-to-black and black-to-clip
      blend far edge either moves/re-anchors the blend consistently or refuses
      with a typed `EditError`; no debug invariant panic.
- [x] Same-track and synced-peer-track insert paths, gap insert regression and
      undo/export sanity are covered by core and CLI tests.
- [x] Docs (`transitions`), standards guard if the rule changes, PLAN and
      ticket updated; full gate passes.

## Plan
- Shared `edit/clip/paste.rs::reanchor_trailing_blend`/`append_at_end_with_blend`
  handles clip appends at a trailing clip-to-black fade end: re-anchor `b` to
  the incoming clip pre-roll (typed `BlendNoHandle` if absent; owned fade span
  refuses `Transition`), leaving gap/non-clip appends after the black side.
  Wired into `insert_segments_on_with` (`blend_boundary_ops`), ripple paste and
  overwrite paste end paths; tests in `edit/tests/clip/{insert,paste}.rs` and
  CLI `behaviour_edit.rs`.
