kind: ticket
status: proposed
area: text
branch:
parent:
blocked-by:

# Subtitle lane with SRT/VTT round-trip and burn-in export

## Context
nile can transcribe media into word-timed transcripts (`nile transcript
show|cut|keep`, `docs/text-edit.md`) and render styled `Segment::Text`
(`docs/pitfalls/text.md`), but there is no caption lane: no `.srt`/`.vtt`
import or export, no editable subtitle timing independent of clip splits, and
no burn-in/sidecar choice on export. Captions are rendered titles, distinct
from annotations (`docs/pitfalls/annotations.md`).

## Acceptance
- [ ] A caption is representable in the model with display start/duration,
      multi-line text and style, addressable and editable through the action
      catalog (add/edit/retime/delete, undoable, playhead rules followed);
      split/trim/ripple follow the chosen representation's documented rules
      (`docs/pitfalls/text.md` updated; format bump + `nile project migrate`).
- [ ] `nile captions import FILE.srt|vtt` parses common SRT/VTT (BOM, CRLF,
      index-less VTT, cue settings tolerated/ignored deterministically), and
      an unparsable cue is a typed refusal with file:line and no partial
      project write (hostile fixture test).
- [ ] `nile captions export FILE.srt|vtt` writes frame-rounded cues, and
      `nile export -o out.mp4 --captions burn|sidecar` renders burned-in
      captions through the export graph or emits a sidecar next to the
      output; the monitor shows captions in proxy/EDL playback or refuses
      with a clear message.
- [ ] OTIO export keeps timeline timing and emits a typed lossy warning for
      captions; `--strict` refuses, matching the existing OTIO lossy policy.
- [ ] Tests: `crates/nle-core` caption parse/model/action tests,
      `crates/nle-cli/tests/behaviour_captions.rs`, export argv tests, and
      TUI render/action tests; `scripts/check.sh` green; docs and demo updated.

## Plan
- Model option A: extend `Segment::Text` with a caption role plus cue
  metadata; option B: a separate `Segment::Caption`. A keeps text rendering
  and editing reuse but couples cue semantics to titles; B keeps the caption
  clock clean but duplicates text plumbing. Decide in the claim commit and
  record why.
- Reuse the transcript word clock for "create caption from transcript
  range" once cues exist (separate slice if large).
- SRT/VTT are plain text; parse and write in `nle-core` (pure), file I/O in
  `nle-cli`/`nle-store` per crate purity.
- Rust concept to teach: making cue timing and style illegal states
  unrepresentable in the enum/struct, and exhaustive `match` over caption vs
  title when resolving render spans.

## Outcome
