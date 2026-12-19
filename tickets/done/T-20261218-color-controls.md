kind: ticket
status: done
area: crop-keyframes
branch: feat/color-controls
parent:
blocked-by:

# Expand eq color controls: temperature, tint, highlights, shadows

## Context

`Effect::Eq` currently carries only ffmpeg `eq` brightness, contrast and
saturation plus keyframes/origin. Color grading needs four more standard
controls on the same effect:

- `temperature`: white balance in Kelvin (`1000..=40000`, neutral `6500`)
- `tint`: green↔magenta balance (`-1..=1`, neutral `0`; positive = magenta)
- `highlights`: tonal luminance recovery/boost (`-1..=1`, neutral `0`)
- `shadows`: tonal luminance lift/crush (`-1..=1`, neutral `0`)

`highlights` and `shadows` are luminance/tone controls, not per-band color
casts. All four are optional per effect, keyframeable with the existing
eased interpolation, and use the same validation across CLI, TUI, action/wire
and project load.

## Decisions (approved 2026-12-18)

1. **Extend `Effect::Eq`**; do not add a separate `color` effect row or TUI
   add key.
2. Temperature is Kelvin `1000..=40000`, neutral `6500`; tint, highlights and
   shadows are `-1..=1`, neutral `0`. `Effect::eq(brightness, contrast,
   saturation)` stays as the compatible constructor and fills neutral new
   fields.
3. Highlights/shadows are tonal luminance controls, not colour casts.
4. Adding fields to the persisted `Effect::Eq`/`EqParams` shapes bumps
   `PROJECT_VERSION` **30 → 31** and `HISTORY_VERSION` **33 → 34**.
   `nile project migrate` gains explicit v30→v31 support; normal load still
   refuses v30 with the migration hint.

## Plan

- Core model (`crates/nle-core/src/timeline/effects.rs`,
  `timeline/keyframe.rs`): add the four fields to `Effect::Eq`, extend
  `EqParams` to seven values, keep `Effect::eq` defaults neutral, extend
  validation (`eq_error`/non-finite checks, base and every key), `at`/keyed
  interpolation, `details`, retime/shift/scale/origin handling and
  `ResolvedEffect` lowering. Add `EffectKeyParams::Eq` fields and
  `from_effect`/`from_resolved` in `action/mod.rs`.
- Rendering: emit optional filters in fixed order: temperature
  (`colortemperature=temperature=K`) → existing `eq` → tint
  (`colorbalance` green/magenta with lightness preserved) → tonal
  shadows/highlights (`colorbalance` all-channel tonal adjustments).
  Neutral new values must emit no extra filters, preserving the existing
  `eq=brightness=…:contrast=…:saturation=…` string and byte-identical output.
  Verify ffmpeg signs/behavior with pixel tests on dark/mid/bright/colour
  swatches.
- Versioning: bump `PROJECT_VERSION` 30→31 and `HISTORY_VERSION` 33→34, update
  version comments/errors, extend `cmd/project/migrate.rs` for v30→v31, and
  update `scripts/version-check.sh`, `docs/history.md`, `PLAN.md`,
  `docs/pitfalls/sequences.md`, `docs/pitfalls/crop-keyframes.md` and
  `docs/clipgen-port.md` version references.
- Front-ends: add `--temperature`, `--tint`, `--highlights`, `--shadows` to
  `nile effect eq` / `:effect eq` (`cli/mod.rs`, `action/parse/effect.rs`,
  `EffectArgs`, `EFFECT_USAGE`); keyed `--at` carries all seven values.
  Extend `EffectKeyParams` and TUI forms/key lists/hints
  (`tui/keys/fx.rs`, `tui/keys/crop_keys/form.rs`, `tui/panels/fx.rs`) with
  unique field jump keys and neutral defaults. Keep the effect row compact by
  showing extra parameters only when non-neutral (or in the edit form).
- Wire/parity/docs: update action samples, protocol wire goldens and
  `scripts/parity` snapshots; document CLI examples, ranges, filter behavior
  and keyframe behavior in `docs/cli.md` and the crop-keyframes note. OTIO
  still reports `eq` as a lossy effect (no new OTIO mapping).
- Proxy/cache: confirm the proxy/render cache key covers the new fields (bump
  `RENDER_VERSION` if not) and pin that changing temperature/tint/highlights/
  shadows invalidates the proxy/cached render.

## Acceptance

- [x] `Effect::Eq`, `EqParams` and `EffectKeyParams::Eq` carry all seven typed
  values with exact bounds/defaults; `Effect::eq` defaults neutral; validation
  rejects non-finite/out-of-range base values and keys with per-field errors.
- [x] Keyed `at` interpolation/easing, origin shifting, retime and scale
  round-trip all new fields; `ResolvedEffect::to_effect`,
  `EffectKeyParams::from_effect`/`from_resolved` preserve them.
- [x] Filter chain emits temperature/tint/tonal filters only when non-neutral
  in the fixed order; neutral output remains the existing `eq=…` filter.
  Pixel/behaviour tests prove warm/cool temperature, green/magenta tint,
  shadow lift/crush and highlight recovery/boost with clipping boundaries.
- [x] CLI and `:effect` expose all four flags and keyed forms; TUI eq form and
  keyframe forms edit all seven values plus key lists; TUI render tests pin
  the fields/hints; proxy cache invalidation is tested.
- [x] Project v31/history v34; v30 files reject with a migrate hint and
  `nile project migrate` converts v30→v31; version-check and all version docs
  pass.
- [x] Action/wire/parity snapshots and docs are current; full `scripts/check.sh`
  passes; review findings fixed on branch.

## Outcome
Implemented on `feat/color-controls`: `Effect::Eq`/`EqParams`/`EffectKeyParams::Eq` carry typed `temperature` (1000..=40000 K, neutral 6500), `tint`, `highlights` and `shadows` (-1..=1, neutral 0), validated per field and interpolated/retimed/scaled/origin-shifted like existing keys. Rendering composes `colortemperature` (when non-neutral) → existing `eq` → lightness-preserving `colorbalance` tint → all-channel tonal `colorbalance`; neutral controls leave the existing filter string byte-identical. CLI/`:effect` flags `--temperature --tint --highlights --shadows`, TUI eq form and key form fields with unique jump keys (`k,i,h,d`), key lists and hints are wired; proxy hashing covers the new serialized fields.

Versioning: `PROJECT_VERSION` v31 and `HISTORY_VERSION` v34; `nile project migrate` accepts v30 and adds neutral colour controls to base effects/keys (backing up/resetting pre-v34 history); docs/version-check/parity snapshots updated. Tests cover validation bounds, interpolation/round-trips, filter order/neutral identity, rendered warm/cool/tint/tonal pixels, migration, CLI/TUI forms, proxy invalidation and sidecar refusal.

Review follow-ups fixed on the branch: `AGENTS.md` compatibility line updated to v31/v34 with approval; `scripts/version-check.sh` now guards version prose in `AGENTS.md` and `docs/standards.toml` (with isolated/restored self-test mutations); stale standards-registry version statements updated; pixel test `eq_colour_controls_clip_at_bounds` covers inclusive endpoints and clipping boundaries.

Verification: full `CHECK_SKIP_INSTALL=1 scripts/check.sh` passed **4,246 tests, 0 failed, 0 ignored** (3,392 default + 854 headless), release build and demo passed.
