# Text-based editing (`nile transcript` and `:transcript`)

Transcripts are stored as content-addressed words in asset source seconds
(`docs/transcribe.md`). Text-based editing selects a range of those words and
maps it to the exact timeline range the playhead and range actions use, so a
transcript edit and `nile replace-range` cut the same timeline seconds.

## CLI

```text
nile transcript show --transcript <t1-…> [--track N]
nile transcript cut  --transcript <t1-…> --words FROM:TO [--track N]
nile transcript keep --transcript <t1-…> --words FROM:TO [--track N]
```

- Word labels are **1-based inclusive** (the numbers `transcript show`
  prints). `--words 2:4` selects words 2 through 4; `--words 2` selects the
  single word 2.
- `show` prints source times (`start..end`); with `--track N` it also prints
  each word's mapped timeline range and marks words that are not on that track
  as `not on timeline`.
- `cut` removes the selected words' mapped timeline ranges. `keep` removes
  the mapped timeline ranges of every **unselected** word in the same
  transcript (the prefix and suffix around the selection), so the selected
  words are what remains.
- `--track` is 1-based and defaults to track 1 (the base video track). A
  selection that maps to no timeline range on that track is refused.
- The edit runs one batch of `Action::ReplaceRange` catalog actions with no
  replacement segments, from the end of the timeline backwards, as one undo
  step. Other synced tracks ripple through the normal edit engine. The
  playhead lands on the selected words' start in the resulting timeline.

## Mapping

For the target track, the transcript's asset builds a `TimeMap` from its
clips: `asset_in`/`asset_out` and clip speed, with gaps and transitions as
holes. A selection's source span is the minimum selected word start to the
maximum selected word end; `TimeMap::inverse_range` maps each overlapping
source piece back to half-open timeline seconds. Adjacent timeline pieces
merge, a selection crossing a gap or a repeated asset yields multiple
ranges, and every range is in the same timeline seconds as the playhead,
`replace-range` and marker anchors. A selection with no shown source overlap
is refused with `NoTimelineRange` naming the track and asset.

Cut on a range containing a segment transition is refused by the range action
itself (`ReplaceRange` overlap rule); trim or remove the blend first.

## TUI

`:transcript [HASH]` opens the transcript panel. With no hash, the active-track
clip under the playhead names the asset and its unique stored transcript is
opened (the `listen.transcript` rule); multiple transcripts name their hashes
in the refusal. The panel shows `#label  source..source  mapped..mapped  text`
with the target track in the title.

- `j`/`k` or `↓`/`↑` move the word cursor; `g`/`G` or Home/End jump to ends.
- `v` anchors the selection at the cursor; moving extends it. Without an
  anchor the cursor word is the selection. `v` again clears the anchor.
- `d` cuts the selection and `K` keeps it (cuts the unselected prefix/suffix).
- `Enter` seeks the playhead to the selection's mapped timeline start.
- `q`/Esc closes the panel; other keys are ignored while the panel is open, so
  close it to return to timeline transport and editing keys.

Both CLI and TUI use `nle_core::transcript_edit::plan_transcript_edit`, so the
mapped ranges, action order, focus and refusal messages cannot drift between
front-ends. The plan is pure; the existing `Session`/action path applies,
undoes and saves it (live server when one owns the project).

## Tests

- `crates/nle-core/src/timemap.rs`: inverse range over speed, offsets, holes
  and repeated spans.
- `crates/nle-core/src/transcript_edit/tests.rs`: exact source→timeline
  mapping through trim/speed/offset, merged split clips, multi-range cuts,
  keep complement, out-of-range/empty/track refusals.
- `crates/nle-cli/tests/behaviour_transcript_edit.rs`: a CLI cut on a 2x offset
  clip lands on the same timeline range as `replace-range` and the playhead;
  keep cuts the complement; refusals name the problem; one undo restores.
- `crates/nle-cli/src/tui/tests/transcript_panel.rs`: command loading, panel
  rendering, `d` cut as one undo, `K` keep, Enter seek and the missing-store
  refusal.

## Rust notes

- **Extend one owner:** `TimeMap::inverse_range` lives beside `map_range`
  rather than duplicating source/timeline arithmetic in the transcript code.
- **Decide then apply:** `plan_transcript_edit` returns plain actions and a
  focus; front-ends only load the transcript and run the plan. The plan is
  unit-tested without a session, filesystem or TUI.
- **Order matters:** `ReplaceRange` ripples, so the actions are emitted from
  the highest timeline start down; one action batch keeps the cut one undo
  step and the mapped focus lands on the selected text.
