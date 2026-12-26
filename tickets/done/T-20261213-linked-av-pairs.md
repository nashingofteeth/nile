kind: ticket
status: done
area: sequences
branch: feat/linked-av-pairs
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

- [x] `Clip` carries an optional link id (the next free project version; old
      files refuse). One `AddLinked` catalogue action allocates the id in the
      model and inserts the video and audio clips as one batch, so
      `nile add --linked`, `:add --linked` and the wire sample share it and
      one undo removes both.
- [x] Existing clips can be linked too: a `Link` catalogue action groups two
      or more clips on distinct tracks — video+video for multi-cam angles from
      different assets, video+audio for sync sound — in one undo entry;
      linking a single clip, a duplicate member or two clips on the same track
      is refused.
- [x] A trim, ripple delete, speed change or range op on one member applies
      to every member as one undo entry, mapped by timeline position rather
      than source offset: a multi-cam pair on tracks 1/2 with different
      `asset_in` values trims to the same timeline edge, each member adjusting
      its own source span; if a member lacks the source handle for the edge
      the whole edit is refused (no half-linked apply). An unlinked
      overlay/audio edit stays local. A range op splits all members at the
      range boundaries and lifts/extracts only the inside: material outside
      the range stays byte-identical, as `DeleteRange --lift` promises.
- [x] `nile unlink --clip N` (`:unlink`, catalogue action `Unlink`) removes
      clip N from its group (a two-member group clears both; a larger group
      keeps the rest linked); a later edit affects only the unlinked clip.
- [x] `behaviour_linked_av` proves add/link/trim/delete/speed plus one undo
      and the partial range split; `behaviour_linked_video` proves a two-track
      multi-cam pair with distinct assets and `asset_in` offsets stays aligned
      across trim, speed and range ops; `hostile_*` covers a dangling link id,
      same-track/duplicate members, insufficient media at a linked edge, and a
      link group that includes the base track (synced once, never twice —
      including a video+audio pair where the video is the base track).
- [x] `docs/pitfalls/sequences.md` and the AGENTS track-scoped bullet name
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

Branch `feat/linked-av-pairs`, commits `f9d7aa64`, `58cd7763`, `d3f9bc4f`,
`d820462c`, `e4d89707`, `5b08843f` (plus this close). `LinkId(NonZeroU32)` and optional
`Clip.link` land in project v34 / history v37; `AddLinked`, `Link` and
`Unlink` are catalog actions with matching `action_table!` rows, parsers,
parity snapshots and CLI/TUI spellings (`nile add --linked`, `:add --linked`,
`nile link [-–clip N|--clips A,B|A B]`, `nile unlink --clip N`, `:link`,
`:unlink`). AddLinked allocates the link id in the model, inserts both clips as
one batch (adopting format on a rate-less sequence) and one undo removes both.
Existing clips link on distinct tracks (single/duplicate/same-track refused).
A single resolver in `action/run/linked.rs` (with range planning split into
`linked/range.rs`) expands linked trims, gap-edge trims, ripple/plain deletes,
speed changes, splits, extends and range ops to every member mapped by
timeline position; the plan is built before applying, so a member without a
source handle/handle or whose extend would delete it refuses the whole edit.
Base sync uses `plan_sync_skipping`/`ripple_other_tracks_skipping` so a link
member moves once (video+audio base, video+video); unlinked edits stay local
and unlinked projects serialize/export identically (`link` omitted when
`None`). Range lift/extract splits all members at the range boundaries, assigns
shared fresh link ids to right remainders (clearing lone remainders), and
leaves outside segments byte-identical. Unlink clears a two-member group and
detaches one member of a larger group; model validation rejects dangling,
zero and same-track link groups. `Atom::Clip.link` preserves links through
sidecar undo/redo; migrate converts v25/v26/v28/v29/v30/v31/v32/v33→v34 and
resets pre-v37 history.

Tests: `behaviour_linked_av.rs` (add/link/trim/delete/speed/partial range split/
unlink/one undo), `behaviour_linked_video.rs` (distinct assets/source offsets
across trim/speed/split/range and linked extend refusal), `hostile_linked.rs`
(dangling/same-track/zero links, single/duplicate/same-track members,
insufficient linked handle, once-only base sync, partial SplitAll, offset range
partner, v33/v36 refusal), plus core adoption and validation coverage.
`PITFALLS.sequences.042` registers the rule; `AGENTS.md` and
`docs/pitfalls/sequences.md` name it; `docs/history.md`, `PLAN.md`, CLI docs,
README and parity snapshots are current.

Review: `nile-review` found F01.1–F07.1 (partial SplitAll dangling right half,
offset range partner link clearing outside touched ops, linked Extend deleting a
short member, AddLinked bypassing format adoption, missing standards registry
entry, unclosed ticket, and base sync skipping an offset survivor whose link
was cleared); F01–F05 fixed in `e4d89707`, F07 fixed in `5b08843f` with
`LinkedPlan.skip_sync` separating op tracks from base-sync skips and post-plan
sync planning, and F06 is this close. Full branch gate (`CHECK_SKIP_INSTALL=1 scripts/check.sh`): **4,765
passed, 0 failed, 0 ignored** (3,804 default + 961 headless), clippy
default+headless, rustdoc, release build/demo and python suites pass; local
shellcheck skipped (CI strict).

Residual: linked transitions/blends and misaligned gap-layout trims are not
specially mapped (deferred); link groups remain implicit via shared ids rather
than a project-level table, with validation enforcing ≥2 distinct tracks.

Friction: `nile add --linked` needs an existing audio track (the model action
has explicit `track`/`audio_track`), and parity JSON flags needed single-quote
handling in the shared `:cmd` tokenizer tests; the review found the range
normalization and SplitAll edge cases that focused happy-path tests missed.
