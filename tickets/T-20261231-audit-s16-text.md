kind: ticket
status: active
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
- [ ] F16.1: `a_text_sharing_a_segment_id_is_refused_on_load` in
      `crates/nle-core/src/project/tests/validate_text.rs` refuses duplicate
      ids with a clip and with another text on validate and JSON load.
- [ ] F16.2: `validate_rejects_text_on_an_audio_track` in
      `crates/nle-core/src/timeline/tests/model.rs` refuses text on an audio
      track with the text-specific message, including after a JSON round-trip.
- [ ] F16.3: `text_trim_in_and_plain_trim_out_leave_gaps_while_ripple_trims_ripple`
      pins plain `i`/`o` gap growth and one-frame clamping plus ripple `I`/`O`
      sliding/shrinking.
- [ ] F16.4: `unicode_quotes_and_newlines_match_between_still_proxy_and_export`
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
