# Sequences

`Project { media, sequences, active }` holds one or more editable timelines.
The media pool is shared; `fps`, `video`, `timeline`, `playhead` and `audio`
belong to a `Sequence`. Project files are v30 (v11 added sequences, v12 media
groups, v13 annotations, v14 clip-relative timeline anchors, v15 crop windows,
v16 crop keyframes, v17 render expectations, v18 audio post, v19 subject-box
checks, v20 per-sequence export presets, v21 chapter marker titles, v22
sequence fit modes, v23 crop origins, v24 optional crop-keyframe easing, v25
the sequence audio source, v26 sequence-level point markers, v27 the per-track
sync opt-out, v28 text segments, v29 generalized effect keyframes, v30 colored
dip transitions); older files are rejected, never silently migrated.
`nile project migrate` is the explicit one-way rewrite for v25 point markers,
the v26→v27 sync default, v28 effect keys and v29 files to v30 (backing up a
pre-v33 history sidecar); v27 files are refused (rebuild), as are later bumps.

## One active sequence, one undo stack

- `Project` derefs to the active sequence, so `project.timeline` and
  `project.fps` stay the sequence-agnostic spelling every edit path already
  uses. Read the active sequence explicitly (`active_sequence()`,
  `active_id()`) only when the id itself matters.
- `Document` owns `Histories` keyed by sequence id and routes every edit,
  asset change, undo and redo through `project.active_id()`. Switching
  sequences switches undo; never share one stack across timelines.
- History sidecars are v33 (`stacks` keyed by id, plus grouped changes,
  media groups, annotations, timeline anchors, per-effect keyed stacks and
  origins/easing, sequence audio settings, subject-box checks and chapter
  marker titles).
  Pool edits are recorded in the sequence active at the time; undoing one
  still validates against every sequence, so an asset used elsewhere refuses
  loudly.
- Media-group changes are project-wide but recorded on the active sequence's
  stack; changing a group from another sequence can strand older entries.
  Annotations are sequence-scoped for this reason.
- `history.list`/`nile history` derive their log from **that** sequence's
  stack: project-wide changes (assets, groups) appear in whichever stack was
  active when they were recorded. Reviewing, like `nile show`, is read-only
  and does not switch the active sequence.
- `Project::select_sequence` is model-only. Use `Document::select_sequence` in
  a front-end so the history switches too.
- The TUI switcher (`s`) and `:sequence ls` / `nile sequence ls` sort by name
  (case-insensitive, id tie-break). Sorting never changes identity: `/`
  filters by name/id, and digits then Enter (`<N>enter`) switch to the
  sequence whose **id** is N, not the Nth row. Esc clears a search without
  switching.
- `S` toggles the **settings panel** for the active sequence: `j/k` select a
  row; Enter/Space cycles `fit`, `export_preset`, `audio_source` and
  `normalize` (the audio write is undoable), while the fade rows prefill
  `:sequence audio --fade-in|--fade-out`; `fps`, canvas and project counts are
  read-only. Value reads are live from the session, not a panel copy.
- `active` is persisted session state, like the playhead: `Document::save`
  writes it, `Document::select_sequence` does not bump `revision`.

## Save and validation span sequences

- `Project::validate` walks every sequence and checks unique ids, a valid
  `active`, a positive `fps` no larger than `i64::MAX / 86400` (one frame must
  let a full 24-hour timeline fit an `i64` frame count), a non-zero output
  canvas, and that every `Derived` origin names an existing source. It also
  refuses any sequence, group, annotation, asset, clip or transition id at
  `u32::MAX`.
  `u32::MAX` is reserved: allocators hand out at most `u32::MAX - 1`, then
  return `ProjectError::IdExhausted`; the CLI import/detect counters and
  `add_asset` follow the same rule.
  `parse_fps_arg`, `Project::add_sequence*`, `Project::derive_sequence*` and
  `Document::add_sequence` reject `--fps 0` before it can reach `grid_time`
  (which divides by the rate); the same paths return
  `ProjectError::FpsTooLarge` for a rate above that ceiling, so no load or
  create reaches unchecked frame arithmetic.
  `Document::add_sequence`/`derive_sequence` and the TUI also refuse a zero
  width/height before saving.
  Loading rejects a project with no sequences.
- Segment ids are unique **within a sequence, across every track**: clips and
  transitions share the space (`next_clip_id` spans tracks) and gaps have
  none. `Project::validate` refuses a duplicate as
  `ProjectError::SegmentDuplicate(sequence, segment)`, so a hand-edited
  `nile.json` cannot make `--clip` ambiguous; `Project::load`,
  `Project::save`, `Document::save` and `History::apply` all run that check.
- `History::apply` clamps the edited sequence. `Document::save` uses
  `clamp_project_all`, so a sequence that is not active is still clamped
  before the file is written: its clips to their media and its stored
  playhead to `[0, that sequence's own last_frame]` (a negative cursor would
  serialize as an unreadable `"-5/1"`). A save validates a copy
  first, so a refused save leaves the in-memory document untouched.
- `asset_usage` spans every sequence: removing a pool asset must stay refused
  while any timeline uses it.

## Where the sound comes from

`Sequence::audio_source` is a setting, like fit and the export preset:
`Mix` (the default) sums every unmuted track's audio, including a video
clip's embedded sound; `Tracks` uses audio tracks only, so camera scratch
sound stays out of a clip that has its own mic. Export and proxy both read it;
`Tracks` also disables the classic single-video concat path, which cannot
silence embedded audio. The clip plan sets it on the derived sequence only
when it composes a separate mic; a show without one inherits `Mix`.

A non-base track opts out of the base-track ripple with `nile track sync N
off` (or `:track sync N off`, undoable); the project file stores
`"sync": false`. The first video track is always the master and
`clamp_project` forces its flag back on; validation refuses a persisted
master opt-out.

A synced track loses the span the base edit actually removed, not the span
between the old and new suffix boundaries: a head trim (`I`) takes
`[clip start, playhead)` from every synced track, a tail trim (`O`)
`[playhead, clip end)`, and a gap-region or blend trim its addressed span.
`TrimIn`/`TrimOut` carry that `RemovedSpan` from the trim plan into
`apply_synced_with_span`, like `Delete` passes `delete_span`; suffix matching
would read a head trim as its tail and shift the other tracks' media out of
sync. The same structural `TimelineShift` moves sequence-level point markers
(`reanchor_sequence` in `docs/pitfalls/annotations.md`) so markers stay on the
content a ripple moves. A trim that changes no length (non-ripple `i`/`o`, a
no-op) still plans no sync ops and leaves markers put.

`Document::set_audio_source` bumps the revision and the sequence's manual-edit
count on a real change but records no undo entry (a settings write, like
`set_fit`). A derived sequence records the override in its origin spec, so
`sequence regenerate` keeps it instead of resetting to the source; a
same-value set still pins that spec key without a revision bump.

## Inserting into a rate-less sequence

A sequence starts with `fps: None`. `nile add` fills it from the first clip via
`Document::set_sequence`, and the catalog paste path applies the same rule:
`Action::Paste`/`PasteRange` call `Project::adopt_inserted_fps` **before**
planning the insert and take the exact probed rational from the inserted clip's
pooled asset. One helper covers the TUI pool insert, `:paste` and `nile paste`
because they all run `Action::Paste`.

- It fires only when the target sequence has no rate and the insert lands on a
  video track; an existing rate is never overwritten.
- A gap, an audio-track insert, or an asset with no probed video rate leaves
  `fps` `None` — no guessing from duration or a neighbouring clip.
- Adopting first is what keeps the edit and its undo entry consistent: the
  insert is clamped and snapshotted on the adopted grid, so a later
  `Document::save` cannot re-clamp the clip outside the recorded history (which
  would make undo refuse). A refused paste restores the previous rate, so a
  failed edit never leaves the sequence re-rated.
- Like the first-clip setting it is a model write with no undo entry, so
  undoing the paste leaves the adopted rate in place.

## Fit

`Sequence.fit` is `stretch` (the historical default: scale each clip to the
canvas, ignoring aspect), `contain` (preserve aspect and pad — transparent on
an overlay so it does not occlude lower tracks), or `cover` (preserve aspect
and centre-crop). It applies at each clip layer's scale step, after authored
effects. A keyed crop is not exempt: it is an ordinary canvas-space window
resolved per frame, placed on the *source* canvas, and that canvas maps onto
the output with the same fit, so a 4:3 asset under `contain` is letterboxed
(inside and outside the window) rather than stretched.

`sequence add/derive --fit`, `:sequence fit ID FIT` and the protocol's
`sequence.fit` set it. It is a settings write: revision + `manual_edits`, no
undo entry, and a no-op changes nothing. A non-stretch fit cannot be expressed
by `edl://`, so the monitor proxies it; the proxy hash includes the fit.

## Front-ends

- TUI: `:sequence ls`, `:sequence N`/`:sequence use N`, `:sequence add NAME
  [--width W --height H|--canvas P] [--fit F] [--fps RATE] [--preset TIER]`,
  `:sequence derive --from N --name NAME [--size WxH|--canvas P] [--fit F]
  [--fps RATE] [--preset TIER]`, `:sequence fit ID FIT`, `:sequence
  audio-source ID mix|tracks`, `:sequence preset ID [TIER|--inherit]`,
  `:sequence regenerate ID [--force] [--preset TIER|--inherit]`. Switching
  resets the active track (tracks are per sequence), adopts the target's
  stored playhead, saves the project, and rebuilds the monitor.
  `s` (toggle; also closes) and bare `:sequence`/`:seq` open a **snapshot** switcher: rows and
  details are read on open and on `r`, Enter switches through the same
  `select_sequence`, and `a`/`D`/`R` only prefill the add/derive/regenerate
  command — the panel never writes by itself.
- CLI: `nile sequence ls|add|use|derive|preset|regenerate|audio|audio-source`; `--sequence N` on
  `show`, `edl` and `export` reads/renders that timeline without changing the
  stored active one.
  `show --json` always prints the whole project, so it refuses `--sequence`
  rather than rewriting `active` in the machine-readable output.
- `sequence audio [--normalize [BOOL]] [--fade-in S] [--fade-out S]` changes
  the active sequence's `AudioSettings` and records a `Change::Audio` (undoable
  like an edit). No flags prints the current setting. A settings change is a
  manual edit (`manual_edits` bumps) and a no-op records nothing. Fades are
  parsed with the ordinary time grammar (`0.5`, `1:02.5`), so a negative value
  is refused before the model sees it. The TUI spells it `:sequence audio …`
  through `Session::set_audio` (direct: Document/History + save; remote: the
  typed `sequence.audio` call); the protocol mirrors it as a CAS model write
  and every `SequenceSummary` carries `audio`.
- `AudioSettings` is a typed struct with `#[serde(default)]`: a missing `audio`
  object reads as normalize off / fades zero. `Project::validate` refuses
  negative fades (`SequenceAudio`), but a fade longer than the timeline is
  allowed and clamped at export — clips may arrive after the setting.
- The status row names the active sequence only when there is more than one,
  so single-sequence output is unchanged.

## Export preset

`Sequence.export_preset` is the sequence's **default** quality tier
(`ExportPreset`: preview/balanced/max), with `#[serde(default)]` so a missing
field reads as balanced. It is a settings write, not a timeline edit:
`Document::set_export_preset(id, tier)` updates the in-memory model, bumps the
revision and `manual_edits`, and records no undo entry; **it does not save**.
The CLI saves after calling it, while the TUI lets `persist_and_refresh` run
its foreign-write check first (a shell write is adopted, not clobbered).
`set_export_preset` is id-addressed, so a command can configure a non-active
sequence; a repeat of the same tier is a no-op. On a `Derived` sequence the
tier is also pinned in `origin.derived.spec.preset`; a same-value set still
writes that pin without bumping the revision (like `set_audio_source`).

`Document::inherit_export_preset(id)` is the explicit clear: it removes the
spec key, moves the live tier to the source's current tier, and bumps
revision/`manual_edits` only on a real change. A root sequence has no source
to inherit, so it refuses with `SequenceNotDerived`. The CLI spelling is
`nile sequence preset ID --inherit` (the TUI `:sequence preset ID --inherit`,
the wire `sequence.preset {inherit:true}`); `--inherit` conflicts with a tier.

- `nile export` (and `:export`) with no `--preset` resolves the selected
  sequence's tier after `--sequence N` selects it; an explicit `--preset`
  wins. `nile bench` still defaults to all three tiers.
- `nile job submit` with no `--preset` reads the target sequence's tier from
  `sequence.list`; `nile job batch` without the flag gives **each** sequence
  its own tier. The server receives the resolved tier in `JobExport`; it does
  not re-resolve from the snapshot.
- `sequence.add` accepts an optional `preset` (missing = balanced) and
  `sequence.derive` copies the source tier unless its optional `preset`
  overrides. `sequence.preset {base_revision, id, preset|inherit}` is the CAS
  setter; `sequence.list`/`SequenceSummary` carry `preset`. Additive, so
  `PROTOCOL_VERSION` stays 6.
- The CLI's `nile sequence ls` prints `· preset <tier>` on every row; the
  TUI's `:sequence ls` row prints `· <tier>` without the word `preset`.

## Derived sequences

`Sequence.origin` is `Root` or `Derived { from, spec }`, and every sequence
carries a monotonic `manual_edits` counter (undo does not decrement it).

`nile sequence derive --from N --name NAME [--size WxH|--canvas P] [--fit F]
[--fps RATE]` (the TUI spells it `:sequence derive …`) copies the source
sequence's **snapshot**:
tracks/segments, effects, audio post, settings, and the default export preset
(`--preset` overrides the copy's tier). This is deliberately not a live
derivation:

- The source and copy share the media pool, but not their timelines or undo
  stacks. Editing either leaves the other untouched.
- `--size`/`--canvas`/`--fit`/`--fps` override the copy's canvas/framing/grid;
  without them the source settings are copied. `--canvas` names a size
  (`16x9`, `9x16`, `1x1`, `4x5`, `4x3`); `--fit` is `stretch`, `contain` or
  `cover`. An explicit fit is recorded in the derive spec, so a refresh keeps
  it; an inherited one follows the source.
- The copy is not made active and starts at playhead 0 with `manual_edits = 0`.
- **Expectations are copied**, with fresh annotation ids and the copy's
  sequence id. Their clip anchors stay valid because the timeline is identical;
  this prevents a derived render from checking green-on-nothing. Notes and
  markers stay on the source (a separate note-copy policy is not decided).
  Copied expectations keep their review status; the check still runs.
- The new sequence is a whole-project model write (revision bump), not an
  undoable edit; its history starts empty. `spec` is
  `{"kind":"copy"}` plus `fps`/`video` overrides when supplied, so a later
  regeneration can distinguish an inherited canvas from a chosen one.
  An explicit `--preset` is recorded as `spec.preset`; an inherited tier is
  **absence**, not a copied value, so regeneration can tell "keep the source
  tier" from "keep preview". A copy derived before `spec.preset` existed
  cannot be told apart from an inherited one, so a plain regeneration follows
  the source's current tier. Repair it once with
  `nile sequence regenerate ID --preset TIER` (add `--force` if the copy has
  manual edits): the command records the pin from then on. A tier that
  happened to equal the source at derive time is still ambiguous until the
  user re-pins it, because the spec never recorded which choice was made.
- `sequence.derive` exposes the same operation over the protocol. Additive, so
  `PROTOCOL_VERSION` stays 6.

## Regenerating a derived sequence

`nile sequence regenerate ID [--force] [--preset TIER|--inherit]` (TUI:
`:sequence regenerate ID [--force] [--preset TIER|--inherit]`, protocol:
`sequence.regenerate {base_revision, id, force, preset|inherit}`) refreshes a
`Derived` snapshot from its **current** source.
`Project::regenerate_sequence` builds a candidate project and swaps it
in only after validation, so every refusal leaves the original untouched;
`Document::regenerate_sequence` then resets the target's stack and bumps the
revision.

- It copies the source's timeline, `fps`, `video`, `audio` and default preset,
  then reapplies the spec's explicit `fps`/`video`/`preset`: a chosen override
  survives a source change, and an absent one tracks the source.
- `--preset TIER` re-pins the tier in the regenerated spec (the one-time
  legacy repair); `--inherit` removes the key and follows the source again.
  The two flags conflict; without either the recorded choice is untouched.
- The target keeps its id, name and active flag. Its playhead is preserved but
  clamped to `Sequence::last_frame` on the new timeline.
- **Manual edits gate:** `manual_edits > 0` refuses with
  `ProjectError::SequenceHasManualEdits` unless `--force` (CLI) / `force`
  (wire) is set. Timeline edits, preset changes and annotation
  add/remove/resolve each count — a note is manual work a refresh would
  discard. Force discards the edits and resets `manual_edits` to 0.
- **Annotations:** regeneration replaces **all** target annotations with fresh
  copies of the source's expectations (new ids, target sequence id). Target
  notes and markers are dropped — a timeline-anchored note may name a clip the
  source no longer has; the manual-edit gate refuses a copy that has them
  unless forced. The source keeps its own annotations. This one rule also
  covers force: it never leaves a half-refreshed annotation set.
- Regeneration is a whole-sequence write, not an undo entry: the target's
  history is replaced with an empty stack (its old entries name a timeline
  that no longer exists), and `undo` refuses until a new edit. The CLI and
  server save both the project and the history sidecar.
- The listing marks derived rows `· from #N` and shows `· N manual edit(s)`
  when the gate would refuse a plain regeneration.
- Regeneration adds no project field (the spec is a JSON value), so it needs
  no version bump of its own; `PROTOCOL_VERSION` stays 6 (the method is
  additive).
