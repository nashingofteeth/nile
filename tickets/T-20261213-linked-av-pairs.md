kind: ticket
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Linked A/V pairs with detach

## Context

Linked A/V was deferred at M4. Every `Clip` is independent, so placing the
same asset on a video and an audio track produces unrelated clips; trimming,
ripple-deleting, moving or retiming the picture leaves the sound behind. The
base-track sync ripple covers "every other track shifts", not a deliberate
pair that must stay frame-aligned when the audio sits on a non-base track.

This is an explicit link group, not automatic A/V sync: a pair is created on
request (or by a future import) and can be detached.

## Acceptance

- [ ] `Clip` carries an optional link id (the next free project version; old
      files refuse). One `AddLinked` catalogue action allocates the id in the
      model and inserts the video and audio clips as one batch, so
      `nile add --linked`, `:add --linked` and the wire sample share it and
      one undo removes both.
- [ ] A trim, ripple delete, speed change or range op on one member applies
      to the other as one undo entry; an unlinked overlay/audio edit stays
      local. A range op splits both members at the range boundaries and
      lifts/extracts only the inside: material outside the range stays
      byte-identical, as `DeleteRange --lift` promises.
- [ ] `nile unlink --clip N` (`:unlink`, catalogue action `Unlink`) clears
      the group; a later edit affects only the addressed clip.
- [ ] `behaviour_linked_av` proves add/trim/delete/speed plus one undo and
      the partial range split; `hostile_*` covers a dangling link id, mixed
      track kinds, and a link on the base track (synced once, never twice).
- [ ] `docs/pitfalls/sequences.md` and the AGENTS track-scoped bullet name
      the link rule; an unlinked project stays byte-identical on export.

## Plan

- `LinkId(NonZeroU32)` allocated beside clip ids in the model;
  `Clip.link: Option<LinkId>`. The newtype makes absent and `0` distinct.
  `Action::Paste` carries one segment and one track, so a link pair needs its
  own `AddLinked` action rather than two pastes (which would be two undos).
- One resolver expands an action on clip N to its group; `resolve_track`
  already finds the clip's own track. The sync planner must not re-shift a
  member the link already moved.
- `AddLinked` and `Unlink` are catalogue actions: variant plus
  `action_table!` row, matching `SPECS`/`Cmd` entries and both parity tests;
  `nile add --linked`/`nile unlink` route through `run_action`, never a
  parallel edit path.
- Detach is additive; adding media never auto-links without the flag.
- Bump `PROJECT_VERSION` to the next free version (v28 if it lands first)
  and refuse the previous one; rebuild via `./demo.sh`. Add `link` to
  `Atom::Clip` in `edit/history/change.rs` and bump `HISTORY_VERSION` in the
  same change, or undo drops the link; pin the sidecar refusal.
- Teach: model the pair as one edit intent over two segments, so undo and the
  message line stay single-entry; `Option<LinkId>` keeps unlinked clips
  cheap.

## Outcome
