kind: ticket
status: done
area: transitions
branch: fix/audit-rational-safety
parent:
blocked-by:

# Audit hardening: typed refusals for numeric overflow and unbounded work

## Context

The 2026-12-14 audit at `93ed0e8e` found several paths where hostile but
accepted rationals or sizes panic (`Ratio` operators and `.expect` on checked
rational ops), wrap in release, or spin: S06 (F06.1/F06.2/F06.4/F06.5),
S13 F13.2 (unbounded crop densify), S15 F15.1 (trim duration subtraction),
F15.2 (clamp's unchecked source crossings) and F15.3 (`--dump-size` accepts
arbitrary dimensions and silently falls back). The model already promises
typed `EditError::TooLong` / `ProjectError` refusals for extreme input; these
paths were bypassing the checked time helpers.

## Acceptance

- [x] `parse_speed_percent` returns exact `percent / 100` for decimal input
      (`0.7` → `7/1000`, `33.33` → `3333/10000`), still refusing ratios and
      non-positive values — core parse test.
- [x] `set_speed_on` (including transition side retiming and side sizes) uses
      checked rational ops and returns `EditError::TooLong` for an overflowing
      rate/fps instead of panicking — `edit/tests/speed.rs`.
- [x] One checked transition-side span/rate helper (`TransitionSource::
      checked_span`/`checked_rate`) is used by transitions, trim/blend,
      expect words and the ffmpeg graph; a hostile side refuses/skips rather
      than panicking — `blend_trim`, expect words and graph tests.
- [x] `nile trim` refuses an overflowing exact-rational `--in/--out` span
      without panicking — `hostile_io` case.
- [x] `clamp_to_media` survives an extreme accepted fps and returns notes
      instead of panicking — `edit/tests/clamp.rs` + CLI hostile case.
- [x] `crop_passes_at` caps densify at the pass's render window; a far-future
      key does not iterate past the clip end — crop unit test + hostile CLI.
- [x] `--dump-size` rejects invalid/oversized grids (exit 1, no allocation
      abort) — `hostile_io` case.

## Plan

- Add checked rational helpers at the timeline boundary (`checked_offset_of_source`,
  `TransitionSource::checked_span`/`checked_rate`) and route edit/trim/expect/
  graph callers through them. `Result`/`Option` makes the overflow case an
  explicit refusal instead of a debug panic; keep decide/apply split.
- Parse speed percentages from digits into an exact `Ratio<i64>` rather than
  crossing `f64` (`approximate_float` was the wrong tool for a user decimal).
- Bound loops by their rendered window (`pass.render_end`), and validate the
  dump grid before allocating the ratatui buffer.
- Teach: checked arithmetic is the Rust idiom for `Ratio` here because its
  operators panic/wrap; `.expect` is only for validated invariants, and a
  checked helper returning `Option` lets callers choose the typed error.

## Outcome

Landed on `fix/audit-rational-safety` in `2479099e..8f870713` (seven commits):
checked rational helpers and exact decimal speed parsing; ffmpeg
`TransitionRate`/`CropSpan` refusals; CLI trim span and `--dump-size`
refusals; false-green narrowing from the first review (crop, trim/blend,
`ensure_blend_fits` raw sites) closed in `32bb2e7c`; crop pass timestamps and
keyed offsets checked in `8f870713`.

Addressed audit findings: F06.1, F06.2/F02.1, F06.4, F06.5/F02.2, F13.2,
F15.1, F15.2, F15.3 (plus review-found raw sites in crop/trim/transitions).

Full gate: `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed on `8f870713` —
3,701 tests passed (2,988 default + 713 headless); line/complexity budgets,
clippy, rustdoc, docs paths, version check and demo all green. Two read-only
review passes found and closed the remaining raw-rational paths.

Residual risk: the UI/expectation crop wrappers return an empty plan on
unrepresentable authored times, while the exporter uses the checked variant
and refuses `CompileError::CropSpan`; pre-existing raw arithmetic in untouched
trim/edge paths remains for a later slice.
