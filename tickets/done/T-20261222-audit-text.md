kind: ticket
status: done
area: text
branch: fix/audit-text
parent:
blocked-by:

# Audit fixes: text validation, wire paste and path escaping

## Context

Audit pin `d74939b9` S16/S08 text findings:

- F16.1 / F08.1: `filter_value` only single-quotes at the filtergraph level and never escapes `:` or `'` for ffmpeg's option parser, so explicit font paths (and temp text paths) containing those characters compile but fail in ffmpeg; the export unit test pins the broken spelling.
- F16.2: `validate_paste_segment`'s `Segment::Text` arm checks track kind and `validation_error()` but not sub-frame duration, so a wire `Paste` with a sub-frame text is accepted and then silently clamped to one frame instead of refused typed.
- F16.3: the model-validation refusal clauses (empty/control/oversize text, out-of-range size, empty/control font path, sub-frame duration) have no direct `nle-core` validation/load test, and `PITFALLS.text.001` does not cite one.
- F16.4: `Rgb::parse` accepts a leading `+` in a hex pair via `u8::from_str_radix` (`#+f0000` parses as `{r:15,g:0,b:0}`).

## Acceptance

- [x] Font and text temp paths containing `:` and `'` export through drawtext; unit/export tests assert both-level escaping and a running ffmpeg export test renders the special-character font path.
- [x] A wire `Paste` with a sub-frame text segment is refused typed (`InvalidText`) and leaves the project unchanged.
- [x] `nle-core` tests pin invalid text segments refused on load/validate (text, size, font path, sub-frame duration) and the model tests pin unsigned `Rgb::parse`.
- [x] `PITFALLS.text.001`/`.002` cite the text validation/model tests and `scripts/standards.sh` passes.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Make `filter_value` escape `\`, `:` and `'` for the option parser before graph quoting (mirroring LUT path escaping), update the graph/export test expectations, and add a real export test with a copied font named with `:` and `'`.
- Add the project-frame minimum duration check to `validate_paste_segment` for `Segment::Text`, using the same typed refusal as direct `:text add`.
- Add `crates/nle-core/src/project/tests/validate_text.rs` covering load/validate refusals and `crates/nle-core/src/timeline/tests/text.rs` covering `Rgb::parse`; update the text registry guard citations.
- Commit in logical slices (core validation/parse, ffmpeg escaping/tests), run focused tests, clippy and the full gate, then review and close the ticket.

## Outcome

Completed on `fix/audit-text`, commits `7eb35d3e..76792545` (ticket close follows):
- `filter_value` escapes `\`, `:`, `'` for the option parser then graph
  quotes, matching LUT paths; the export expectation is corrected and
  `hostile_text::a_font_path_with_special_characters_exports` renders a real
  font copied to `font:a'b.ttf`;
- `validate_paste_text` refuses a sub-frame wire text with the same typed
  `InvalidText` as direct `:text add`, while a one-frame text stays exact;
- `project/tests/validate_text.rs` covers text/style/font/sub-frame refusals
  through both `validate` and `load`; `timeline/tests/text.rs` covers unsigned
  `Rgb::parse` (signed `#+f0000` is refused);
- `PITFALLS.text.001`/`.002` cite the new validation/model guards and
  `docs/pitfalls/text.md` records the two-level path escaping.

Full gate at `76792545`: 4532 passed (3626 default + 906 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean.

Deferred: `hostile_text` duplicates the system-font candidate list because
`nle-ffmpeg`'s `SYSTEM_FONTS` is crate-private; the helper can read a shared
constant if font resolution becomes public.
