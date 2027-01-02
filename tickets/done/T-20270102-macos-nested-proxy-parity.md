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
(>=45 dB) so hardware-encoded macOS proxies are compared on pixels rather than
non-deterministic container bytes. Focused `proxy::tests::nested` 5 passed;
fmt and diff checks pass. Ticket range `main..HEAD`; quick gate pending.
