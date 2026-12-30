kind: ticket
status: done
area: mpv-ffmpeg
branch: fix/audit-render-media
parent:
blocked-by:

# Harden render, media, proxy and report edge cases

## Context
The 2026-12-30 audit found image-matte paths skipped the local `./` guard
(S08 F01.1), detect used lossy non-UTF8 paths (S08 F02.1), audio-only monitor
material was ignored (S10 F01.1), streaming left partial overlapping blends
(S10 F02.1), the proxy render version did not track the matte filter rewrite
(S10 F03.1), static odd crop omitted `exact=1` (S17 F03.1), and opaque text
cards were mapped to `FrameSource::Black` in reports (S17 F05.1).

## Acceptance
- [x] `Effect::ImageMatte` masks route through the local-path guard before
      ffmpeg's URL parser, preserving protocol-looking paths.
- [x] `detect`/`detect-edits` builds OsString argv with `local_path_arg_os` so
      non-UTF-8 input paths preserve their bytes instead of a lossy U+FFFD path.
- [x] `has_material` includes unmuted audio-track material; stream snapping
      keeps every overlapping transition whole.
- [x] `RENDER_VERSION` advances for the matte filter rewrite.
- [x] Static crops emit `exact=1` to match geometry/CV tracking.
- [x] Report mapping distinguishes opaque text cards from all-gap black.
- [x] Unit/CLI guards, docs/PLAN/ticket current; quick gate passes.

## Plan
- Use `nle_ffmpeg::paths`/`local_path_arg` for image-matte movie paths and
  `local_path_arg_os` in detect; validate UTF-8 before a detect rebuild saves a
  project asset (the `--list` path preserves raw bytes).
- Extend `has_material` and stream transition snapping loops.
- Bump `RENDER_VERSION` with a history comment and add `exact=1` in static
  crop filter.
- Map text cards to a report source that is not black.

## Outcome
- Branch `fix/audit-render-media`, commits `d8db30c3`, `eb1e47c9`, `c1d27e3a`, `2b3b99a4`, `115d3301`, `8b42a1a7`, `84c0e65b` plus this close.
- `Effect::ImageMatte` movie paths apply the local `./` guard before ffmpeg
  URL parsing; `detect::build_args` returns `OsString` argv through
  `local_path_arg_os` so non-UTF-8 paths keep their bytes; `has_material`
  includes unmuted audio tracks; stream snapping iterates overlapping
  transitions to a fixed point; `RENDER_VERSION` bumps 16→17; static crops
  emit `exact=1`; opaque text cards report `FrameSource::Text` and
  `FrameLocation::Text` rather than black.
- Tests: image-matte colon-path export and filter chain, detect non-UTF-8
  argv bytes and local colon routing, audio-only and muted `has_material`,
  overlapping transition stream snap, render version and report pins, static
  odd crop graph check, report/expect text-card checks.
- Review follow-ups: README render pin bumped; `REPORT_VERSION` bump to 3 with
  version-probed store load; `has_material` requires fps/canvas so audio-only
  projects without settings do not start a failing preview; detect refuses
  non-UTF-8 paths on rebuild/append while `--list` keeps raw bytes; apply and
  report doc comments corrected; standards registry remapped image-matte path
  and added the opaque text-card rule.
- Second-round review follow-ups (`84c0e65b`): `absent --black` no longer
  fails opaque text cards (they are neither the named asset nor black), the
  `chain_exact` doc names the keyed-pass `scale` `threads=1` rationale with a
  focused chain/chain_exact test, matte path rows cover absolute/parent and
  `files:` prefix-lookalike paths, and `offset_content` drops its unused
  `exact` parameter.
- Docs/PLAN/ticket updated (`docs/pitfalls/crop-keyframes.md`,
  `docs/pitfalls/mpv-ffmpeg.md`, `docs/pitfalls/render-report.md`,
  `docs/standards.toml`).
- Quick gate (`scripts/check.sh --quick`): 4,939 passed, 0 failed, 0 ignored before the final review doc/test-only cleanup; focused tests/checks reran after (19 effects, 12 report passed); then after second-round fixes: 102 `expect::`, 20 `timeline::tests::effects`, 13 `graph::tests::effects` passed, plus standards/doc-budget/line-budget/complexity/tickets/diff checks. Quick gate pending rerun (primary runs); full gate runs on merged `main`.
