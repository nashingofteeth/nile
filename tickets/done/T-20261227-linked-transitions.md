kind: ticket
status: done
area: transitions
branch: feat/linked-transitions
parent:
blocked-by:

# Linked transitions and blends

## Context
Explicit `Clip.link` groups already map trims, deletes, speed, split, extend and
ranges across video and audio members (project v34/history v37). Transitions
and effects still bypass that resolver: adding or editing a blend on one member
leaves linked video peers and audio partners out of step, a linked clip can be
consumed whole into a transition-only span, and effects only land on one video
member. Linked range/delete also mishandle blends on peer tracks.

## Acceptance
- [x] Adding a transition on a linked clip plans one blend on every linked video
      member at the same seam (with matching linked sides, fade sides allowed
      when absent); editing kind/length maps to every member's matching blend.
      Audio (non-video) members trim the same side spans and hold the transition
      span as a gap; retiming updates those trims/gaps and refuses missing
      handles/layouts before any op. A fade that would consume a linked clip
      whole refuses.
- [x] Effect add/replace/key/remove/clear on a linked clip applies to every
      video member of the group (audio members skipped) in one undo entry and
      keeps each adjacent transition side in sync; keyed keys beside blends
      still refuse.
- [x] Linked delete/range/trim operations around blends keep peer tracks valid:
      range splitting/removing on other members handles adjacent/in-range
      transitions like `delete_range_on` (restoring surviving handles), and
      when a linked transition is removed with a surviving linked neighbour,
      that neighbour's audio compensation trims/gaps are restored too.
- [x] Core and CLI behaviour tests cover multi-cam video+video add/edit/retime,
      linked A/V gap compensation, full-clip consume refusal, linked effects
      fanout, and delete/range around blends; docs/standards/PLAN/ticket current;
      full gate passes.

## Plan
- New `action/run/linked/transitions.rs`: resolve seam link groups by id,
  preflight video members and audio side layout, then plan `edit::add_transition`
  per video track on a clone (addressed track first so the blend id is stable)
  and rewrite audio tracks with trims/gap compensation; edit maps each member's
  adjacent blend and retimes trims/gap by the duration delta. Reject mismatched
  layouts with `LinkGroup` before applying anything.
- `edit/transitions.rs`: refuse consuming a linked clip (`c.link`) into a
  full-clip fade instead of dropping its neighbour relationship.
- `action/run/transition.rs`: route linked add/edit through the linked plan so
  base sync runs once via `LinkedPlan::skip_sync`; playhead lands on the
  addressed blend as before.
- `action/run/effect.rs`: resolve link groups and plan the same effect action
  across every video member on a clone, applying via `linked::apply_plan`.
- `linked/range.rs`: split clips at cut boundaries first, select the cut pieces
  plus adjacent/in-span transitions, and run `edit::delete_range_on` on a temp
  project per track group so blend restoration matches single-track semantics;
  shared post-pass restores audio compensation for linked transitions removed
  with a restored surviving neighbour on delete/range.
- Rust concept: a decide/apply split over a cloned project lets every member's
  batch be validated before one `History` entry, and link ids map clips by
  identity rather than positional indices; `Option<LinkId>` keeps unlinked
  transitions/effects local.

## Outcome
- Branch `feat/linked-transitions`, commits `a870c997` (linked transition
  add/edit, audio gap compensation, effect fanout, blend-aware range/delete,
  tests/docs/standards) and `b4e9527d` (nile-review fixes F01.1-F01.5:
  audio-member range spans, transition-only range propagation, full-span
  extract gap cleanup, unlinked clip beside a linked transition, shared audio
  gap restoration) plus this close.
- `action/run/linked/transitions.rs` resolves seam link groups by clip id and
  preflights video seams plus audio gap layouts on a clone; adds/edits one
  blend per linked video member and rewrites non-video members with matching
  side trims and a gap holding the blend span (retimes adjust both by the
  duration delta). Full-clip fades refuse linked clips; mismatched/missing
  layouts refuse before any op. `action/run/linked/blend_audio.rs` owns the
  audio compensation and semantic-transition-key restoration.
- `action/run/effect.rs` fans add/replace/key/remove/clear out across every
  linked video member in one undo entry while preserving transition-side
  copies; audio members are skipped and keyed-beside-blend guards stay.
- `action/run/linked/range.rs` splits clips at cut boundaries, selects
  adjacent/in-span transitions and gaps between selected pieces, and runs
  `delete_range_on` on a temp track so blend restoration matches single-track
  semantics; `action/run/linked/delete.rs` post-diffs linked/unlinked deletes
  beside blends, removes peer transitions and restores surviving handles and
  shared audio compensation gaps once. Linked trims beside blends keep audio
  gaps aligned.
- Rust concept: a decide/apply split over a cloned project validates every
  member before one `History` entry, and link ids map members by identity
  rather than positional replay; semantic transition keys prevent double
  subtracting a shared audio compensation gap.
- Tests: core `action/tests/run/linked_transition.rs` (9 tests: add/retime/kind,
  edge fades, full consume refusal, effects fanout, trim/delete/range around
  blends, mismatch refusal) and CLI `behaviour_linked_transitions.rs` (8 tests,
  including all five review reproductions). Docs (`sequences`, `transitions`),
  rule `PITFALLS.sequences.043`, `scripts/standards-required.txt`, PLAN and
  ticket updated.
- Review: clean after F01.1-F01.5 fixes verified in `b4e9527d`.
- Full gate: 4,846 passed, 0 failed, 0 ignored (3,864 default + 982 headless),
  release build and demo pass; docs gate passes after this close.
- Residual: linked speed changes beside a transition's audio compensation gap
  are not specially migrated (no schema change this slice); unlinked legacy
  clips linked to a consumed fade owner remain ordinary paths.
