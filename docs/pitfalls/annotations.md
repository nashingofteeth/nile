# Annotations

Read before touching `annotation.rs`, the `Change::Annotations` path, or `nile annotation`. Registry: `PITFALLS.annotations.*`; open rules are listed by `./scripts/standards.sh --report`. Exact validation, undo and anchor rules live in `docs/standards.toml`.

Annotations are notes, not rendered titles (a visible title is `Segment::Text`, `docs/pitfalls/text.md`). Anchors have distinct clocks: a source anchor is media time (asset/group clock) and does not move on timeline edits; a sequence anchor follows the edit's timeline span as an absolute point marker; a timeline anchor is `{clip, source}` and follows the clip's source frame. Ids are project-wide while lists are scoped by `sequence`; `:note` follows the active track's clip. Validation runs on every save (non-empty note/marker text, valid anchors/asset refs/expectations, pooled selectors); a batch defers dropping dangling annotations until the end so `AnnotationRetarget` can repair them, and one sequence's list is the undo unit. Guards: `crates/nle-core/src/annotation.rs` tests, `crates/nle-cli/tests/behaviour_annotation.rs`, `crates/nle-core/src/action/tests/run/clip.rs`, `crates/nle-core/src/document/tests/sequence.rs`.

## Markers and chapters

A marker is a `Marker` with optional title (no separate chapter type); chapter titles are optional and validated. Marker mode is a playhead-following lens, not a reduced keymap; `:marker next|prev` and the `]`/`[` keys are explicit seeks that land on a marker's resolved start, persist cursor state, and write no history on a miss. The row draws `◆` at the marker start through the shared `Viewport` quantizer. Guards: `crates/nle-cli/src/tui/tests/markers*.rs`, `crates/nle-cli/tests/behaviour_markers.rs`.

## Expectations

An expectation is typed payload state (`Expectation`), one grammar shared by CLI `--expect` and `:annotation add`, with each check owning its flags (`expect_from_args`); `crop_stable` is the deliberate CLI superset. Selectors name existing pooled assets/groups on add/load; checks are computed by pure `evaluate`, never stored, and the sequence defaults to the report's while an explicit mismatch is refused. The protocol path expands `~` and requires an absolute report path; TUI verdicts are session state, not project state. Seven checks cover CAM/absent/no-sliver/crop-stable/work-in-frame/words-complete/subject-in-frame; render reports carry fit/canvas and checks model `cover`, never project guesses. Guards: `crates/nle-core/src/expect/tests/**`, `crates/nle-cli/tests/behaviour_annotation.rs`, `crates/nle-cli/src/tests/annotation.rs`.

## Transcripts

A transcript is content-addressed words in source seconds for one asset, not a name; `nile analysis import --asset N FILE` stores it under the project's analysis sidecars. Frame/audio samples are not transcripts. `words-complete --transcript HASH` requires each relevant word to be present in the render's evaluated window; both transcript checks read the render's fit/canvas (source-word timing and cover centring) rather than the project's settings. Guards: `crates/nle-core/src/analysis/transcript.rs` tests, `crates/nle-core/src/expect/tests/validation.rs`, `behaviour_analysis.rs`.
