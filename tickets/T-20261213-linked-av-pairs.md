kind: ticket
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Linked A/V and multi-cam pairs with detach

## Context

Linked A/V was deferred at M4. Every `Clip` is independent, so placing the
same asset on a video and an audio track produces unrelated clips; trimming,
ripple-deleting, moving or retiming the picture leaves the sound behind. The
base-track sync ripple covers "every other track shifts", not a deliberate
pair that must stay frame-aligned when the audio sits on a non-base track.

The same group must also link **video to video** for multi-cam: two or more
angles of one scene on separate video tracks should trim, retime, delete and
split together so they stay frame-aligned while cutting. A link group is
therefore two or more clips across distinct tracks, any mix of video/audio:
video+audio for sync sound, video+video for multi-cam angles (and audio+audio
if useful).

This is an explicit link group, not automatic A/V sync: a group is created on
request (or by a future import) and can be detached.

## Acceptance

- [ ] `Clip` carries an optional link id (the next free project version; old
      files refuse). One `AddLinked` catalogue action allocates the id in the
      model and inserts the video and audio clips as one batch, so
      `nile add --linked`, `:add --linked` and the wire sample share it and
      one undo removes both.
- [ ] Existing clips can be linked too: a `Link` catalogue action groups two
      or more clips on distinct tracks — video+video for multi-cam angles from
      different assets, video+audio for sync sound — in one undo entry;
      linking a single clip, a duplicate member or two clips on the same track
      is refused.
- [ ] A trim, ripple delete, speed change or range op on one member applies
      to every member as one undo entry, mapped by timeline position rather
      than source offset: a multi-cam pair on tracks 1/2 with different
      `asset_in` values trims to the same timeline edge, each member adjusting
      its own source span; if a member lacks the source handle for the edge
      the whole edit is refused (no half-linked apply). An unlinked
      overlay/audio edit stays local. A range op splits all members at the
      range boundaries and lifts/extracts only the inside: material outside
      the range stays byte-identical, as `DeleteRange --lift` promises.
- [ ] `nile unlink --clip N` (`:unlink`, catalogue action `Unlink`) removes
      clip N from its group (a two-member group clears both; a larger group
      keeps the rest linked); a later edit affects only the unlinked clip.
- [ ] `behaviour_linked_av` proves add/link/trim/delete/speed plus one undo
      and the partial range split; `behaviour_linked_video` proves a two-track
      multi-cam pair with distinct assets and `asset_in` offsets stays aligned
      across trim, speed and range ops; `hostile_*` covers a dangling link id,
      same-track/duplicate members, insufficient media at a linked edge, and a
      link group that includes the base track (synced once, never twice —
      including a video+audio pair where the video is the base track).
- [ ] `docs/pitfalls/sequences.md` and the AGENTS track-scoped bullet name
      the link rule; an unlinked project stays byte-identical on export.

## Plan

- `LinkId(NonZeroU32)` allocated beside clip ids in the model;
  `Clip.link: Option<LinkId>`. The newtype makes absent and `0` distinct.
  `Action::Paste` carries one segment and one track, so a link pair needs its
  own `AddLinked` action rather than two pastes (which would be two undos).
  `Link` groups existing clips (the multi-cam workflow after importing angles
  onto separate video tracks), and the group may span several tracks.
- One resolver expands an action on clip N to its group, ordered by track.
  `resolve_track` already finds the clip's own track. Members keep independent
  assets, `asset_in`/`asset_out` and `speed`: a timeline edge maps to each
  member's own source span (timeline delta × speed), and the plan is built
  completely before applying so a clamped/insufficient member refuses the
  whole edit. The sync planner must not re-shift a member the link already
  moved — skip link members in `shift_other_tracks`/`ripple_other_tracks`
  when the group already handled them, for video and audio alike.
- `AddLinked`, `Link` and `Unlink` are catalogue actions: variant plus
  `action_table!` row, matching `SPECS`/`Cmd` entries and both parity tests;
  `nile add --linked`/`nile link`/`nile unlink` route through `run_action`,
  never a parallel edit path.
- Detach is additive; adding media never auto-links without the flag.
- Bump `PROJECT_VERSION` to the next free version and refuse the previous
  one; rebuild via `./demo.sh`. Add `link` to `Atom::Clip` in
  `edit/history/change.rs` and bump `HISTORY_VERSION` in the same change, or
  undo drops the link; pin the sidecar refusal.
- Teach: model the group as one edit intent over N segments, so undo and the
  message line stay single-entry; `Option<LinkId>` keeps unlinked clips
  cheap. The multi-cam case shows why linked edits map by timeline position,
  not source time.

## Outcome
