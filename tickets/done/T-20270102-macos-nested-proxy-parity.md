kind: ticket
status: done
area: mpv-ffmpeg
branch: fix/macos-nested-proxy-parity

# Compare nested proxy parity by decoded frames on macOS

## Context
CI run 53246323392 macOS quick gate failed
`proxy::tests::nested::nested_proxy_render_matches_the_flat_equivalent` and
`trimmed_and_recursive_nested_proxy_matches_the_flat_slice` on byte equality.
macOS proxies use VideoToolbox, whose separate encodes are not byte-identical;
the tests should compare decoded video content.

## Acceptance
- [x] Nested/flat proxy parity tests compare frame count and decoded PSNR
      (>=45 dB) instead of raw container bytes across platforms.
- [x] Focused proxy nested tests pass; fmt/tickets/diff pass.

## Plan
Add a test-local `assert_same_video` helper using ffprobe frame counts and
ffmpeg psnr; use it for nested/direct/trimmed/recursive comparisons.

## Outcome

Replaced raw proxy byte assertions with decoded frame-count + PSNR parity
(>=45 dB), timing/stream metadata equality (start_time/duration/avg_frame_rate),
audio-present/length check with decoded PCM sample tolerance, and a moving
testsrc2 fixture with green/red hue tint so trace order/omission and trim
offsets are distinguishable. Review follow-up fixed s16le sample decoding
(byte-wise diff bug) with `assert_same_video_compares_s16_samples` and asserts
the two source fixtures differ. Focused `proxy::tests::nested` 6 passed;
clippy/fmt/diff pass. Commits `39ecbadc`, `709d42a1`, `96a90519`, `7e5a319c`
(plus this ticket note); quick gate: 5,303 passed, 0 failed, 0 ignored.
- Quick gate (`scripts/check.sh --quick`): 5,303 passed, 0 failed, 0 ignored.
