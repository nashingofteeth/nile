kind: ticket
status: done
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
  refuses `TransitionOnlySpan`), leaving gap/non-clip appends after the black side.
  Wired into `insert_segments_on_with` (`blend_boundary_ops`), ripple paste and
  overwrite paste end paths; tests in `edit/tests/clip/blend_edge.rs` and
  CLI `behaviour_blend_edge.rs`.

## Outcome
- Branch `fix/blend-edge-insert`, feature commit `770859cb` plus this close.
- `edit/clip/paste.rs` adds `reanchor_trailing_blend`/`append_at_end_with_blend`:
  a clip appended exactly at a track end whose trailing segment is a
  clip-to-black fade reanchors the `b` side to the payload pre-roll and appends
  after the blend; a clip without pre-roll refuses with typed
  `BlendNoHandle`, an owned full-fade transition-only span refuses with
  `TransitionOnlySpan`, and gaps/non-clip payloads remain after the black side. Wired
  into `insert_segments_on` blend boundaries, ripple paste and overwrite paste
  end paths; past-the-end payloads still bridge the void with a gap.
- Rust concept: the blend's side source span is an invariant with its live
  neighbour; re-anchor the side to the incoming clip's pre-roll (or return a
  typed refusal) before applying ops instead of letting a debug assert catch
  an invalid adjacency.
- Tests: `edit/tests/clip/blend_edge.rs` (insert/ripple/overwrite trailing fade
  reanchor with pre-roll, typed refusal without pre-roll, gap after fade,
  owned-fade refusal and owner preservation, black-to-clip far-edge reanchor),
  CLI `behaviour_blend_edge.rs`
  (`adding_a_clip_at_a_fade_far_edge_reanchors_or_refuses` with export/undo and
  refused add leaving project unchanged; owned-fade refusal keeping annotation
  and owner). Docs transitions, standards guard list and PLAN updated.
- Full gate: 4,907 passed, 0 failed, 0 ignored (3,912 default + 995 headless),
  release build and demo pass; docs gate passes after this close.
- Review follow-up (`57be8c27`): central `reanchor_pasted_blend` guard refuses
  `TransitionOnlySpan` whenever either transition side carries an `owner`,
  covering owned full-fade a/b re-anchor call sites in insert/range paste/
  overwrite paths and preserving owners/annotations. Added core owned-fade
  far/start-edge guards, moved CLI blend-edge tests to `behaviour_blend_edge.rs`
  (registered both new guard files in `PITFALLS.transitions.013` and the
  transitions guard list), and fixed ticket plan path drift. Full gate: 4,911
  passed, 0 failed, 0 ignored (3,915 default + 996 headless), release build and
  demo pass; docs gate passes after this update.
- Second review follow-up (`a80da864`): owned trailing fades now return
  `TransitionOnlySpan` from `reanchor_trailing_blend` too (matching all other
  owned re-anchor refusals and the docs); guard updated. Full gate: 4,911
  passed, 0 failed, 0 ignored (3,915 default + 996 headless), release build and
  demo pass; docs gate passes after this update.
- Residual risk: the reanchor needs one blend-duration of source pre-roll on
  the appended clip; without it the add refuses `BlendNoHandle` and the user
  must trim/choose an in-point with pre-roll.
