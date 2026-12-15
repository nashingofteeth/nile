# Playhead anchoring

Read before changing an action, a trim, or the TUI's playhead handling.

The policy is shared: `nle-cli/src/session/playhead.rs` provides
`edit_anchor`/`reanchor`, and both the TUI and `nile serve` call it. The TUI
passes its active track; the protocol server passes the base video track.
A multi-action batch is the exception: there is no single edge to follow, so
`nile serve` lands on the last explicit outcome or clamps instead of calling
`edit_anchor`/`reanchor`.

The playhead is stored in the project (`Project.playhead`), snapped to the
frame grid and clamped into the timeline. The TUI opens there, adopts the
file's value on reload, and writes it back through one writer
(the flush writer, `persist_playhead`): after every edit, from `:seek`, and
~1 s after the transport stops moving (plus on quit). A sequence switch also
flushes the leaving sequence's cursor (`select_sequence`), so each keeps its
own. It is session state — no history
entry, and edits still take an explicit `--at`.

- The TUI checks `project_changed()` before a project/history write and
  `register_changed()` before the register; `external_change()` is their union,
  used by the reload watcher. A mismatch returns `Ok(false)`, then reloads; a
  foreign register blocks only the register write, never the project save.

- Normal edits follow the **media frame** (clip id + source), not the
  timecode: a ripple head trim moves the playhead **back** by the trim; a
  gap-left head trim and tail trims leave it put.
- A TUI extend commit lands on the **edge** (the committed target) — otherwise
  a tail extend lands one frame short; `nile extend` keeps the caller's cursor.
  A serve `action.apply` applies the shared media-frame policy to a sole
  `Extend` too (it has no extend mode to suppress the anchor), so it can move
  with the follower — the generic landing rule, not the TUI's exception. Undo/redo restore the **pre-edit**
  position; an extend commit records the **armed edge at commit** so undo
  returns to the edge the commit moved (including after a side flip).
- Deletes: plain (`dd`) keeps the same offset in the resulting gap; ripple
  (`D`) and gap deletes land on the seam between the neighbours. A range
  Extract lands on the range start; a range Lift leaves the offset in the new
  gap (no ripple happened), and a no-op lift reports no playhead.
- **A no-op edit must not move the playhead.** `run_action` reanchors only
  when the outcome `changed`, and no-op actions (`Yank`, `YankRange`, an
  unchanged transition retime) report `false`. Reanchoring a read slid the
  playhead because a transition anchor resolves to the transition's end (and
  `dd` yanks first).
- **A gap/transition anchor keeps the playhead while the segment survives.**
  `edit_anchor` maps a transition to its end (the seam a removal leaves) and
  remembers its identity — the transition id, or a gap's nearest clip ids on
  each side (`left`/`right`) plus its duration as a tiebreaker; clips keep
  their ids across a ripple, and a deleted neighbour is tolerated (the gap
  survives without it). The seam is used only once the segment under the
  playhead is *removed* — an insert, a trim, or an effect elsewhere over a
  gap must not slide it. A ripple that moves a surviving gap leaves it on its
  timecode instead of following the gap's old start into whatever material
  moved under it.
- **Every playhead write clamps to `last_frame`** (`dur - 1/fps`), never
  `end`: an edit that shortens the timeline — or a redo restoring a pre-edit
  position into a shorter one — must not park the playhead past the final
  frame (`Project::last_frame`; the same rule as a seek). `Document::save`
  clamps the stored cursor of **every** sequence, not only the active one.
- **A track or pool change leaves the playhead put** (`reanchors` for tracks;
  the pool is a `Mode`, not an `Action`): it doesn't move the active track's
  media, and `track rm` re-indexes — an anchor taken against the old active
  track would resolve against the wrong one. The guards are
  `a_track_removal_leaves_the_playhead_put` and
  `toggling_the_pool_leaves_the_timeline_playhead_put`.
- **`:marker next|prev` are explicit seeks.** They land on a marker's resolved
  start, persist through `persist_playhead`, and write no history entry; a
  miss leaves the playhead (and the file) untouched. The `]`/`[` keys call
  this same path, so they share every rule here
  (`marker_keys_step_between_chapters` pins the landing, the persisted cursor
  and the unchanged undo depth).
- **Compare the playhead in frames, not floats.** The live position and the
  stored rational come from different computation paths and can differ in the
  last ulp — a float diff re-triggers the transport flush forever
  (`playhead_moved` compares `frame_of`).

## Edge trims

- `i`/`I` address the segment **ending** at the playhead; `o`/`O` the one
  **starting** there (`target::route_at`). At a shared cut those are two
  different neighbours.
- **A trim never deletes a clip.** At the clip's opposite edge the visible span
  clamps to one frame (source span = one frame × speed), leaving a gap or
  rippling as asked; only an explicit delete removes a clip. A gap or a
  transition at its own edge is still consumed.
- **Target first, then snap.** The segment comes from the *unsnapped* `--at`
  (`exact_time`/`raw_index_at`): `1.99` beside a 2.0 cut addresses the left
  clip even though the frame snap lands on 2.0. Only the edge is snapped, and
  it clamps inside the resolved segment.
- `trim_in_on`/`trim_out_on` on a gap *extend the neighbour into it* (extend
  mode's non-ripple grow); the trim keys and CLI ripple gaps first via
  `trim_at_on`. Don't simplify that branch away —
  `extend_moves_an_edge_under_the_same_rules_as_the_tui` guards it.
- An opposite-end extend commit is a delete: by id for a clip, by index for a
  gap. That is extend mode, not a trim.

Implemented by capturing an anchor before `history.apply` and resolving it
after (`PoolState.resume`, restored by `pool_resume`, for the pool). The per-action table
`playhead_placement_after_each_action` pins where each key lands; the rules
one row cannot carry have their own guards:
`tui_undo_restores_the_pre_edit_position_through_run_action` and
`redo_restores_the_clamped_pre_edit_position` (the undo/redo restore),
`extend_commit_undo_returns_to_entry` (the committed edge),
`non_reanchoring_actions_leave_the_playhead_put` (`reanchors`, one row per
non-media action except `track rm`; the `Yank`/`YankRange` reads are covered by
`non_media_actions_do_not_reanchor`) and
`a_track_removal_leaves_the_playhead_put`
(the re-index case), the direct classification `non_media_actions_do_not_reanchor`
(`session/playhead.rs`), `an_edit_over_a_gap_keeps_the_playhead` (a moved
surviving gap stays put) and
`deleting_a_neighbour_clip_keeps_a_surviving_gap_anchor` (a deleted
neighbour is tolerated), `deleting_a_gap_lands_on_the_seam_with_another_equal_gap`
(a removal still leaves the seam, even when an equal gap survives), the
`land` clamp `the_playhead_clamps_to_the_last_frame_after_a_trim` and
`a_restored_frame_past_the_end_clamps_to_last_frame`.
