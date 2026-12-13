kind: ticket
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Keep clip identity on a full-fade transition span

## Context

A full-clip fade against black replaces the clip segment with a
transition-only span (`docs/pitfalls/transitions.md`). The transition owns the
whole source span and its effects, the timeline length is unchanged, and no
clip segment remains. The material is safe, but the clip id disappears: an
effect edit addressed by that id refuses, a clip-relative annotation drops
with a warning, and `dd` recreates the side with a fresh id. Agents and the
TUI address clips by id, so a full fade turns a live target into a dead one.

Decide whether the span carries its owning clip id so id-addressed reads,
effects and annotations keep working, without restoring a duplicate clip
segment.

## Acceptance

- [ ] The chosen shape is recorded: an optional owner id on
      `TransitionSource::Clip` (project bump) or a stable span lookup; a
      second clip segment is not introduced.
- [ ] An effect edit keyed by the consumed clip id reaches the fade side and
      undoes as one entry; a clip-relative annotation survives the fade
      instead of dropping.
- [ ] `dd` on the span restores a clip under the same addressing contract, or
      the ticket records why a fresh id is still required.
- [ ] Project and history versions bump together: `Atom::Transition` in
      `edit/history/change.rs` carries the owner, an old sidecar is refused,
      and undo preserves it.
- [ ] `crates/nle-core/src/edit/tests/` covers add-fade → effect/annotation →
      delete; a `hostile_*` test covers a stale or deleted owner id; the
      sidecar test pins the version refusal.

## Plan

- Prefer `owner: Option<u32>` on `TransitionSource::Clip`: the owner travels
  with serialization and undo, and `None` states the black side honestly.
- Retire the consumed id in the sequence's id space so a later clip cannot
  reuse it while the span lives.
- Bump `PROJECT_VERSION` to the next free version (v28 if it lands first) for
  the serialized field. `TransitionSource` is also persisted in the undo
  sidecar as `Atom::Transition`, so bump `HISTORY_VERSION` in the same change
  (v30 today) and pin the old-sidecar refusal; otherwise undo silently drops
  the owner. Old files refuse, per the compatibility rule.
- Teach: identity is part of the model, not an inference from a neighbouring
  segment; `Option` makes "no owner" a legal, visible state.

## Outcome
