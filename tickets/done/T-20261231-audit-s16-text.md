kind: ticket
status: done
area: tooling
branch: fix/audit-s16-text
parent:
blocked-by:

# Fix S16 text title coverage findings

## Context
The S16 audit of text titles and drawtext lowering found four coverage gaps:
F16.1 validation has no load test pinning that a `Segment::Text` shares the
clip/transition id space and a duplicate id is refused; F16.2 timeline
validation refusing a text segment on an audio track is untested; F16.3 the
text trim guard only checks the out-edge duration, not plain-trim gaps, the
clamped one-frame edge, trim-in, or ripple `I`/`O`; and F16.4 has no regression
guard for unicode/quotes/newlines through CLI/TUI rendering or agreement
between the still, monitor proxy and export pixels.

## Acceptance
- [x] F16.1: `a_text_sharing_a_segment_id_is_refused_on_load` in
      `crates/nle-core/src/project/tests/validate_text.rs` refuses duplicate
      ids with a clip and with another text on validate and JSON load.
- [x] F16.2: `validate_rejects_text_on_an_audio_track` in
      `crates/nle-core/src/timeline/tests/model.rs` refuses text on an audio
      track with the text-specific message, including after a JSON round-trip.
- [x] F16.3: `text_trim_in_and_plain_trim_out_leave_gaps_while_ripple_trims_ripple`
      pins plain `i`/`o` gap growth and one-frame clamping plus ripple `I`/`O`
      sliding/shrinking.
- [x] F16.4: `unicode_quotes_and_newlines_match_between_still_proxy_and_export`
      in `crates/nle-cli/tests/behaviour_text.rs` round-trips unicode, quotes
      and a newline through `nile text add`, renders/exports, and pins ink and
      pixel agreement among still, monitor proxy and export, with a TUI dump
      smoke.

## Plan
- Add direct model validation tests at the project and timeline layers so a
  hand-edited duplicate or audio-track text fails closed on load; the timeline
  test also round-trips through serde to pin the persisted shape.
- Strengthen the text action trim battery with a shape helper over a
  `[gap][text][gap]` track: plain trims grow the neighboring gap and preserve
  timeline length (including far-edge one-frame clamps), while uppercase
  ripple trims shrink the track without creating gap material. Rust concept:
  one shared `dispatch_edge` path for clips/text/adjustments pinned by exact
  segment geometry.
- Add a CLI behaviour test with a title containing quotes, a newline and
  unicode, compare decoded RGB still/export/proxy frames by ink count and PSNR,
  and run `nile edit --dump` as a TUI render smoke under the `tui` feature.

## Outcome
- Branch `fix/audit-s16-text`, commits `6e18e6c5..HEAD`:
  `6e18e6c5` (claim), `a589ae87` (F16.1), `d50916b0` (F16.2),
  `a78a0314` (F16.3), `64567bae` (F16.4), `eedf12b3` (ticket close),
  `59ca458e` (quick gate), plus this review-fix commit.
- F16.1: `a_text_sharing_a_segment_id_is_refused_on_load` pins a
  `Segment::Text` sharing id 1 with a clip and with another text, refusing via
  `ProjectError::SegmentDuplicate` on validate and after a JSON round-trip.
  Rust concept: one sequence-wide segment id set shared by clips, transitions,
  texts and adjustments so id-addressed actions stay unambiguous.
- F16.2: `validate_rejects_text_on_an_audio_track` pins the text-specific
  corrupt message for a text on an audio track, including after serde
  round-trip. Rust concept: exhaustive segment validation at the timeline
  load/save boundary.
- F16.3: `text_trim_in_and_plain_trim_out_leave_gaps_while_ripple_trims_ripple`
  replaces the partial action guard with exact seam pinning for a lone text
  (plain trims leave gaps), a gap-bounded text (plain i/o grow adjacent gaps),
  both plain one-frame clamps, both uppercase ripple trims (no new gap,
  followers slide), the ripple trim-to-one-frame clamp (gap 0..1, text
  1..1/30, gap 31/30..1), and the one-frame trim refusal. Rust concept: shared
  `dispatch_edge` routing for text and clips pinned by exact segment geometry.
- F16.4: `unicode_quotes_and_newlines_match_between_still_proxy_and_export`
  round-trips `Ünïcode "quote" 'apos'\nsecond — café` through `nile text add`,
  verifies the JSON and `show`, runs `nile edit --dump` as a TUI render smoke
  under `tui`, then compares full-frame RGB ink counts, transparent red
  background and PSNR across the still, the one-second monitor proxy and the
  export frame. Rust concept: one export graph drives both monitor proxy and
  deliverable. `docs/pitfalls/text.md` now names the unicode/still-proxy-export
  coverage without growing its 9-line budget.
- Verification observed on the final tree: `cargo test -p nle-core --lib` 1,146
  passed, 0 failed, 0 ignored; `cargo test -p nile --test behaviour_text --test
  hostile_text --test behaviour_still` 5 + 6 + 10 = 21 passed, 0 failed;
  `cargo test -p nile --no-default-features --test behaviour_text` 5 passed;
  `cargo test -p nile --bin nile` 1,052 passed, 0 failed; `cargo clippy
  --locked --all-targets -- -D warnings` and the headless `nile` clippy pass;
  `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps` pass; `cargo fmt
  --all -- --check`, `scripts/line-budget.sh`, `scripts/complexity-budget.sh`
  (20 entries), `scripts/doc-budget.sh` (31 docs, 4,682 lines),
  `scripts/standards.sh` (434 rules: 408 enforced, 0 enforceable, 0 code-shape,
  26 rationale), `scripts/standards-boundaries.sh`, `scripts/docs-paths.sh`,
  `scripts/tickets.sh check` and `git diff --check` all passed.
- Quick gate (`scripts/check.sh --quick`): 5,137 passed, 0 failed, 0 ignored;
  not rerun for the review fix per instruction.
- Review fixes (this review-fix commit):
  - F01.1: the Outcome commit range now runs `6e18e6c5..HEAD` and lists the
    claim, four finding commits, ticket close, quick gate and this fix.
  - F02.1: the text trim guard restores ripple trim-to-one-frame coverage with
    the `trim(true, 1.0, true, true)` row and keeps the refusal on an already
    one-frame text.
  - Review-fix verification observed: focused
    `text_trim_in_and_plain_trim_out_leave_gaps_while_ripple_trims_ripple` and
    `cargo test -p nle-core --lib` pass; `cargo fmt --all -- --check`,
    `scripts/line-budget.sh`, `scripts/complexity-budget.sh`,
    `scripts/doc-budget.sh`, `scripts/standards.sh`, `scripts/tickets.sh check`
    and `git diff --check` pass.
- Not done: none; no push/merge or `main` edits.
