# Sequences

Read before touching sequence storage, switching, audio source, fit, presets, or derived/regenerate paths. Registry: `PITFALLS.sequences.*`; open rules are listed by `./scripts/standards.sh --report`.

`Project { media, sequences, active }` holds one or more timelines over a shared media pool; each sequence owns `fps`, `video`, `timeline`, `playhead` and audio settings. Project files are v33 and History sidecars are v36; older files are rejected and `nile project migrate` is the explicit one-way rewrite from v25/v26/v28/v29/v30/v31/v32 while other bumps rebuild.

## One active sequence, one undo stack

`Project` derefs to the active sequence; `Document` owns `Histories` keyed by sequence id and routes edits/undo/redo through the active id, so switching sequences switches undo. History sidecars v36 key stacks by id and carry grouped changes, media groups, annotations, timeline anchors, keyed effects, sequence audio, subject checks, marker titles and full-fade clip owners; pool edits are recorded on the active stack but validate against every sequence. `history.list`/`nile history` read that sequence's stack without switching; `Document::select_sequence` switches model and history and keeps the active flag out of revision/manual edits; callers save explicitly (`nile sequence use` with a guarded save, the TUI `select_sequence` through `persist_and_refresh`). The TUI switcher sorts by name with `/` search and enters by sequence **id**, not row; settings panel `S` cycles fit/preset/audio-source/normalize with live reads; annotations/markers stay sequence-scoped. Guards: `crates/nle-core/src/document/tests/sequence.rs`, `crates/nle-cli/src/session/tests/`, `crates/nle-cli/tests/behaviour_sequence.rs`.

## Save and validation span sequences

`Project::validate` walks every sequence: unique ids, valid active, positive fps under the i64 frame ceiling, non-zero canvas, valid derived origins, ids in `1..=u32::MAX-1` (zero and `u32::MAX` refused), unique segment ids across all tracks, valid pooled assets/kinds/effects/anchors. `Document::save` clamps every sequence (`clamp_project_all`): clips to media and each stored cursor to `[0, its last_frame]`; validation runs on a copy so a refused save leaves memory untouched. `asset_usage` spans sequences and refuses removing a used asset. Guards: `crates/nle-core/src/project/tests/validate.rs`, `id.rs`, `crates/nle-core/src/document/tests/persist.rs`, `invariants*.rs`.

## Where the sound comes from

`Sequence::audio_source` is `Mix` (embedded video sound + audio tracks) or `Tracks` (audio tracks only), shared by export/proxy; `Tracks` disables the classic concat path that cannot silence embedded audio. Setting it is a settings write (revision/manual edits, no undo) and records the override in derived specs; same-value sets pin without bumping. The first video track is the master; other tracks opt out with `track sync N off` (undoable), while base clamp forces master sync on. Base edits build one structural `SyncPlan { start, delta }` from their before/after tracks (`edit::planned`, `SyncPlan::between`): synced tracks shift/remove that span and sequence markers move by the same shift; no suffix matching or caller hints, and no-op/length-preserving trims leave them. The TUI shows opted-out tracks with a `-` gutter marker (`v2-`) and `(sync off)` in the active track's info tag. Guards: `crates/nle-core/src/action/tests/run/sync*.rs`, `crates/nle-core/src/edit/tests/trim.rs`, `crates/nle-core/src/document/tests/invariants*.rs`, `crates/nle-cli/src/tui/tests/render/{timeline,info}.rs`, `crates/nle-cli/tests/behaviour_sync.rs`.

## Inserting into a rate-less sequence

A sequence starts with `fps: None`; `nile add` and `Action::Paste`/`PasteRange` adopt the exact probed rate from the first video clip via `Project::adopt_inserted_format` before planning the insert. A gap, audio-track insert or rate-less asset leaves `fps` `None`; adopting before planning keeps clamping/undo consistent, and a refused paste restores the previous rate. Like first-clip adoption it is a model write with no undo entry, so undoing the paste leaves the adopted rate. Guards: `crates/nle-core/src/project/tests/sequence.rs`, `crates/nle-core/src/action/tests/run/clip.rs`.

## Fit

`Sequence.fit` is `stretch` (default), `contain` (preserve aspect, pad; transparent on overlays) or `cover` (fill and centre-crop), applied at each clip layer's scale step after effects. Keyed crops are ordinary canvas-space windows on the source canvas mapped through fit. `sequence add/derive --fit`, `:sequence fit` and `sequence.fit` make it a settings write (revision/manual edits, no undo, no-op quiet); non-stretch fit cannot express in `edl://` so the monitor proxies and the proxy hash includes fit. Guards: `crates/nle-ffmpeg/src/graph/tests/compile.rs`, `crates/nle-cli/tests/behaviour_fit.rs`, `crates/nle-cli/src/proxy/tests/`.

## Front-ends

TUI offers `:sequence ls|use|add|derive|fit|audio-source|preset|regenerate|audio`; the switcher is a snapshot panel (Enter switches through `select_sequence`, edit keys only prefill). CLI exposes `nile sequence ls|add|use|derive|fit|rename|rm|audio|audio-source|preset|regenerate`; `--sequence N` on show/edl/export reads without switching (show --json refuses it). `sequence audio` changes settings through `Change::Audio` (undoable, manual edit, no-op silent; fades parsed by time grammar); `AudioSettings` uses `#[serde(default)]`, refuses negative fades but lets long fades clamp at export. Status names the active sequence only when multiple exist. Guards: `crates/nle-cli/src/tui/tests/command/sequence.rs`, `crates/nle-cli/src/tests/grammar.rs`, `crates/nle-core/src/edit/tests/history/`.

## Export preset

`Sequence.export_preset` is the default tier (`preview`/`balanced`/`max`, missing = balanced): a settings write (revision/manual edits, no undo, never saves itself). On derived sequences the tier pins in the origin spec; `inherit_export_preset` clears it to follow the source and root sequences refuse `SequenceNotDerived`; same-value sets still pin without bumping. Export/jobs read the target sequence tier when no `--preset`; `sequence add` accepts `preset`, listings print `· preset <tier>`. Guards: `crates/nle-core/src/project/tests/sequence.rs`, `preset.rs`, `crates/nle-cli/src/jobs/tests/`.

## Derived sequences

`Sequence.origin` is `Root` or `Derived { from, spec }` plus `manual_edits` (not decremented by undo). Derive copies a snapshot (tracks/segments/effects, audio post, settings, preset, expectations with fresh ids) sharing media but not timeline/undo; overrides for fps/video/fit/canvas/preset/audio source are recorded in the spec, the copy starts inactive at playhead 0 with zero manual edits, and the operation is a whole-project model write (revision bump). `sequence.derive` exposes the same path additively; summaries carry origin/manual edits while specs stay in `project.show`. Guards: `crates/nle-core/src/project/tests/sequence.rs`, `crates/nle-protocol/tests/wire_call.rs`, `crates/nle-cli/tests/behaviour_sequence.rs`.

## Regenerating a derived sequence

`Project::regenerate_sequence` builds/validates a candidate and swaps only on success; `Document::regenerate_sequence` resets the target stack and bumps revision. It copies the source timeline/settings and reapplies spec overrides; `preset` re-pins, `inherit` clears the pin (conflicts), target keeps id/name/active and clamps its playhead; `manual_edits > 0` refuses unless `force`, which discards edits and undo; annotations are replaced by fresh copies of source expectations; sequence markers are regenerated; no project field is added. Guards: `crates/nle-core/src/project/tests/sequence.rs`, `crates/nle-cli/tests/behaviour_sequence.rs`, `crates/nle-cli/tests/serve_intent.rs`.
