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

- [ ] `Clip` carries an optional link id (project bump to v28; old files
      refuse); `nile add --linked` (plus `:add --linked` and the wire field)
      places a video and an audio clip sharing it.
- [ ] A trim, ripple delete, speed change or range op on one member applies
      to the other as one undo entry; an unlinked overlay/audio edit stays
      local.
- [ ] `nile unlink --clip N` (`:unlink`, catalogue action `Unlink`) clears
      the group; a later edit affects only the addressed clip.
- [ ] `behaviour_linked_av` proves trim/delete/speed plus one undo;
      `hostile_*` covers a dangling link id, mixed track kinds, and a link on
      the base track (synced once, never twice).
- [ ] `docs/pitfalls/sequences.md` and the AGENTS track-scoped bullet name
      the link rule; an unlinked project stays byte-identical on export.

## Plan

- `LinkId(NonZeroU32)` allocated beside clip ids; `Clip.link:
  Option<LinkId>`. The newtype makes absent and `0` distinct.
- One resolver expands an action on clip N to its group; `resolve_track`
  already finds the clip's own track. The sync planner must not re-shift a
  member the link already moved.
- Detach is additive; adding media never auto-links without the flag.
- Bump `PROJECT_VERSION` to v28 and refuse v27 files; rebuild via
  `./demo.sh`. `HISTORY_VERSION` only if the change payload grows.
- Teach: model the pair as one edit intent over two segments, so undo and the
  message line stay single-entry; `Option<LinkId>` keeps unlinked clips
  cheap.

## Outcome
