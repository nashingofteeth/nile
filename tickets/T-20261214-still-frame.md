kind: ticket
status: active
area: mpv-ffmpeg
branch: feat/still-frame
parent:
blocked-by:

# Export one timeline composite frame as an image

## Context

Agents can already get source stills (`nile frames`, numbered PPMs plus a
manifest) and camera contact sheets (`nile sheet`, PNG/JPEG), but neither
answers "show me the timeline at 12.5 s". The monitor's single-frame PNG lives
only in `.nile/project-<file>/cache/still/<hash>.png`: it is a prunable cache
with hashed names, needs the TUI paused at the playhead, and renders at proxy
size. Exporting a full preview and extracting a frame with ffmpeg is the
current workaround.

Add `nile still` as the direct answer: render exactly the composite frame the
export graph produces at one timeline position, write it as an image chosen
by the output extension, and print or record its timeline frame identity.

## Acceptance

- [ ] `nile still --at 12.5 --out frame.png` writes a PNG of the composite
      timeline at 12.5 s; `--at` accepts seconds or timecode and is quantized
      to the sequence frame containing it. `--sequence N` selects a
      non-active sequence (default active).
- [ ] The still is the export graph's frame: topmost unmuted video layer,
      effects, crops, speed, and a mid-blend transition all match the
      exported frame at the same index; muted tracks drop out. A two-layer
      behaviour test with distinct colours at the same timestamp asserts the
      upper layer, and a mid-dissolve test asserts a blended (not black or
      single-source) frame.
- [ ] Output format follows the extension (`.png`, `.jpg`/`.jpeg`, `.ppm`
      at least), ffmpeg failures are a typed error, and the output is replaced
      atomically so a failed render never leaves a truncated image or follows
      a symlink.
- [ ] `--json` prints one object naming timeline frame, exact timeline time,
      sequence id, output path and pixel dimensions; the image and metadata
      agree on the quantized frame.
- [ ] `nile still --at` past the end or before 0 refuses with a clear message
      (not a black frame), and `--at` inside a gap writes a black frame.
- [ ] `crates/nle-cli/tests/behaviour_still.rs` (or the image behaviour
      battery) covers argv → image + metadata, the two-layer/top-layer case,
      the blend case and the out-of-range refusal; the full gate passes on
      both default and `--no-default-features`.

## Plan

- Reuse `nle_ffmpeg::still_quiet`'s export-graph path (`compile_export_with_quality`
  → `apply_output_range` for one frame → `-frames:v 1`) as the single source
  of truth; do not write a second filtergraph or sample pixels directly.
  Factor the graph/range piece into a testable decide/apply split (the
  export plan and the one-frame argv) so tests can assert the frame index and
  inputs without spawning ffmpeg.
- Place `nile still` beside `frames`/`sheet`; parse `--at` with `cli_time`
  and quantize using the project fps (`frame_of` / checked frame helpers),
  never by ffmpeg's own seek rounding. Refuse an empty timeline and times
  outside `[0, dur)`.
- Default canvas is the sequence canvas (drop the monitor's proxy-size
  downscale). Do not slice tracks in a way that drops the blend at the
  requested frame; if the long-source decode is a concern, reuse the same
  input seeking the export graph already does. No cache entry: the caller's
  `--out` is the artifact (matching `nile sheet`).
- Encode via ffmpeg's extension-inferred encoder with the image written to a
  unique temp beside `--out` then renamed (reuse `sheet`'s safe-image writer
  shape). Teach: one render graph is the contract for export, preview and
  stills; a single frame is a range of length one, and exact frame identity
  comes from model rationals, not from ad-hoc float seeks.
- Docs: add the command to `docs/cli.md` and the `README.md` shorthand; note
  the still-in-blend behavior in `docs/pitfalls/mpv-ffmpeg.md`. No project or
  history version bump: this reads the project and writes an external image.

## Outcome
