kind: ticket
status: done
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

- [x] `nile still --at 12.5 --out frame.png` writes a PNG of the composite
      timeline at 12.5 s; `--at` accepts seconds or timecode and is quantized
      to the sequence frame containing it. `--sequence N` selects a
      non-active sequence (default active).
- [x] The still is the export graph's frame: topmost unmuted video layer,
      effects, crops, speed, and a mid-blend transition all match the
      exported frame at the same index; muted tracks drop out. A two-layer
      behaviour test with distinct colours at the same timestamp asserts the
      upper layer, and a mid-dissolve test asserts a blended (not black or
      single-source) frame.
- [x] Output format follows the extension (`.png`, `.jpg`/`.jpeg`, `.ppm`
      at least), ffmpeg failures are a typed error, and the output is replaced
      atomically so a failed render never leaves a truncated image or follows
      a symlink.
- [x] `--json` prints one object naming timeline frame, exact timeline time,
      sequence id, output path and pixel dimensions; the image and metadata
      agree on the quantized frame.
- [x] `nile still --at` past the end or before 0 refuses with a clear message
      (not a black frame), and `--at` inside a gap writes a black frame.
- [x] `crates/nle-cli/tests/behaviour_still.rs` (or the image behaviour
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

Landed on `feat/still-frame`, rebased cleanly onto `main` `7145c082`
(`89d66aa0..e7acb72f`, claim at `4a3bf0bc`).

- `nile still --at TIME --out FILE [--sequence N] [--json]` renders one
  composite frame at deliverable quality on the sequence canvas, quantizing
  `--at` with exact i128 rational floor into the containing frame. Empty
  timelines and times outside `[0, dur)` refuse; a gap is black; `--sequence`
  selects without switching; `--json` reports `sequence`, `timeline_frame`,
  `timeline_time` (rational), `output`, `width` and `height`.
- `nle-ffmpeg` factors `still_command`/`still_args` (decide/apply split) and
  adds `still_export_quiet` (deliverable quality) beside the monitor's
  preview-quality `still_quiet`.
- Images encode by extension (`.png`, `.jpg`/`.jpeg`, `.ppm`, …) through a
  private randomly named sibling temp directory that is renamed over `--out`
  and dropped on failure; `sheet` shares the helper. Non-UTF-8 `--out` refuses
  before rendering (deviation from the Plan's `cli_time`/f64 quantization:
  exact rationals were used instead, and a temp dir replaced the single temp
  file for symlink safety).
- `behaviour_still.rs` covers metadata/pixels/quantization, non-active
  sequence selection, top layer + muted tracks, mid-dissolve (matched against
  export frame 52), gap/out-of-range, formats, symlink/atomic failure,
  non-UTF-8 refusal and a planted temp symlink. Docs: `docs/cli.md`,
  `README.md`, `docs/pitfalls/mpv-ffmpeg.md`, parity help snapshots.

Review S03 (pre-rebase `16ad0c3a`) found F03.1 (non-UTF-8 path lossy →
leftover temp) and F03.2 (predictable temp symlink); both fixed in
`c9346b1e` with guards. F03.3 is the close. Re-review S04 at `cdc88d8a`
found F04.1 (stale rebased hashes/totals) and F04.2 (the planted-symlink
guard raced a fast child); `e7acb72f` makes the temp dir explicitly 0700 and
adds the deterministic `image_temp_is_private_random_and_dropped` test.
Full `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed on the rebased tree:
default 3,003 / headless 727 → `test totals: 3,730 passed, 0 failed,
0 ignored`; demo completed.

Follow-up `test(still)` (`cdc88d8a`) adds the deferred still-vs-export
comparisons on `testsrc2` media: a 2× clip with eq and a half-width crop at
frame 17, and a 30000/1001 sequence at frame 47 (`behaviour_still.rs`,
lossless export fixture).
