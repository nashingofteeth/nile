# Transitions

Read before touching `add_transition`, `trim_blend_on`,
`trim_beside_blend_on`, the transition parts of `set_speed_on` / extend, or
the export's `xfade` chain.

- **A blend is part of both neighbours.** `add_transition` gives each side
  `dur × that neighbour's rate` and trims the same span off the clip, so the
  material is used once; clip↔clip shortens the timeline by `dur`, clip↔black
  leaves it. `a`/`b` stay contiguous with the neighbouring clips and
  `span / dur` is the rate at the seam.
- **The ends of a neighbour clip are the ends of the transition.** `o`/`O`
  inside moves the blend's right edge (the preceding clip's out *and* the
  following clip's in), `i`/`I` its left; the clip on the moved side covers
  what the blend gives up, so the sides stay contiguous at the same rate
  (`trim_blend_on`).
- **A trim on a clip's visible span beside a blend moves the blend's near
  edge**, not a gap: `o` on the preceding clip moves its left edge, `i` on the
  following clip its right. A trim at the blend's *outer* edge is a no-op; at
  the blend's own edge it removes the transition (never the neighbour clip). `i`/`o` grow the blend (timeline length unchanged);
  `I`/`O` keep its `dur` and ripple. Growing needs handle material — pre-roll
  before the following in-point, post-roll after the preceding out-point — and
  refuses with `BlendNoHandle` when the asset has none
  (`trim_beside_blend_on`).
- **Extend moves the side with the edge** (`move_blend_edge`); a *ripple*
  extend shifts the side (`shift_blend_side`), or the material plays twice.
- **A side carries its neighbour's effects.** A transition renders that
  neighbour's material, so `TransitionSource::Clip` owns a copy of its effect
  list: `add_transition` copies it, the three effect edits
  (`add`/`remove`/`clear`) keep it in sync through the same `EditOp` batch
  (`sync_effect_sides`, so undo restores both), and the export's `xfade`
  chain applies it. Without this the monitor and export jumped back to the
  ungraded picture inside the blend. The proxy hash includes the side's LUTs
  too.
  Extend mode hops to the blend's far end (`blend_far_end`).
- **Retime resizes the blend, not the sides' rates.** `retime_transition_on`
  (the `x`/`X` frames form, `r`'s `--percent`, and `transition --frames/--dur`)
  replaces `dur` and scales each clip side's span by `new/old`, so the
  neighbour keeps its rate and gives up or takes back the extra material. Two
  clip sides change the timeline by `-delta` (a longer blend shortens it); a
  black side leaves it. The original cut is the blend's far edge, so `--at`
  accepts it too; a trailing fade has no cut, so its far edge is the timeline
  end, and `--at` accepts that end too; insufficient handles refuse
  (`BlendNoHandle`); one undo batch.
- **Speed.** A speed change retimes the sides the retimed clip owns
  (`set_speed_on`): the blend's `dur` and the cut (`a.src_out` / `b.src_in`)
  stay put and the inner edge follows (it is also the neighbour's in/out), so
  one rate covers the clip and its sides.
- **Deleting a segment beside a blend removes the blend too.** `dd` on a
  clip leaves its visible span as a gap, removes the adjacent transition, and
  restores the other side's borrowed handle; `D`/`delete --ripple` removes the
  target and the blend, restoring the surviving side. A gap beside a blend does
  the same on a ripple delete. If no clip handle survives, the blend span joins
  the neighbouring gap. At the timeline edge a fade has no neighbour, so its
  span joins the gap a plain delete leaves (`edge_span`). A base-track ripple
  delete syncs the other tracks by the addressed clip/gap span
  (`apply_synced_with_span`), not by the suffix the restored handle shifted;
  an edge blend removed with the clip extends that span, but a blend whose far
  side is a surviving gap is folded into that gap and does not. Every base edit
  plans its sync from the **clamped** before/after base: a paste past EOF
  ripples its effective length, a dropped sub-frame payload ripples nothing,
  and the structural insertion point wins over a raw `--at` (a gap absorbed
  before a blend grows at its old end; an insert at a blend's far edge grows at
  the blend start).
- **Removing a transition gives its trimmed frames back.** `dd`/`D` re-extend
  the neighbours, but only where they still line up exactly (same asset,
  contiguous source); one edited since is left alone and that material is
  really gone. Never merge them (before `x` they were two segments). The
  playhead anchor is the transition's **end**.
- **Range delete looks only at the range boundary.** The first blend restores
  the surviving left clip's tail; the last restores the surviving right clip's
  head; blends wholly inside the range disappear with it. If no clip handle is
  restored beside a gap, the removed span joins that gap, and the two seam gaps
  fold, so the `two adjacent gaps` invariant still holds.
- **A range Lift leaves a gap, not a ripple.** `DeleteRange` carries `ripple`
  (default `true`, so old requests keep Extract); `--lift` (visual `D`) sets it
  false. A lift replaces the range's exact span with one gap, folds boundary
  gaps, and does not shift the other tracks. A blend inside the range is
  dropped with the span it owned and its outside neighbour keeps the handle it
  already had: no outside segment is rewritten, so every whole-segment lift is
  coherent and needs no refusal. Extract still restores boundary handles.
- **A blend is opaque in the edit model and video-only.** The export can still
  reveal lower picture through a black side: on an upper track with picture
  below the span, the surviving side fades its alpha (and audio) and the
  overlay shows the lower composite, for both `dissolve` and `fade`. With no
  lower picture, or on the base track, a black side stays the xfade-to-black.
  An insert/paste inside a blend or at its start is refused
  (`EditError::Transition`, as `_` does there); the far edge is a boundary and
  is accepted; an overwrite `p` consumes a blend whole;
  `add_transition` refuses a non-video track because the export graph emits
  video `xfade` chains an audio track never consumes. A composite span is
  widened to contain a transition whole — a partial crossfade isn't
  expressible.
- **An edge edit never separates a blend from its clip.** A gap inserted at a
  blend's far edge moves the blend with the incoming clip (before it), on the
  same track and through the base sync. An overwrite starting/ending inside a
  blend makes the surviving neighbour reclaim its handle up to the paste
  point; a black side has none, so it refuses naming the blend
  (`OverwriteBlend`) rather than injecting black. A range paste at a blend
  start/far edge re-anchors that side to the range's edge clip; a range whose
  first/last segment is a transition (`RangeTransition`), or a transition
  pasted alone on either paste path (`PasteOrphanTransition`), is refused: a
  transition is an edit at a cut, not standalone material.
- **A full-clip fade is a transition-only span.** When a fade covers a
  clip's whole visible span and the other side is black, `add_transition`
  replaces the clip segment with the transition: the side carries the whole
  source span and its effects, the timeline length is unchanged, and there is
  no clip segment left. Clip-id addressing for that span is gone (effects
  edits by id refuse; a clip-relative annotation drops with a warning, and
  undo restores both). A clip↔clip seam still refuses a full overlap, as does
  a clip already fading at its far edge (two adjacent transition-only spans
  would have no clip between them); `at_least_a_frame` is skipped only for the
  black-sided case. A trim or retime through the span refuses with
  `TransitionOnlySpan` (no clip is left to give a handle back to); `dd`
  restores that side as a clip with a fresh id, same source, effects and rate,
  so deleting a full fade cannot discard the only copy of the material.
- **A retime may shrink an adjacent blend to one frame.** If keeping the
  blend's `dur` would leave the retimed clip under a frame, `set_speed_on`
  shrinks every blend it touches to one frame, scales both sides to the new
  `dur` (each side keeps its own rate), and lets the outside neighbours
  reclaim the freed source at their visible edges. The retimed clip takes the
  rest, so it keeps 29 frames of a 1 s clip at 200% with a 1 s blend. Refuse
  (`SpeedBlend`, naming the blend) only when even a one-frame blend plus a
  one-frame clip cannot fit; one undo entry covers the clip, the blends and
  both neighbours.
- **A blend trim needs only a clip on the moved side.** A black side is
  skipped, so trimming through a head/tail fade or a fade to a gap works; a
  clip side with a missing/stale neighbour still refuses (`NoClipSide`).
- **The row draws the boundary as a bare colour change**; a dotted box glyph
  sits mid-cell and reads misaligned against the left-aligned `▏`.
