kind: ticket
status: active
area: tooling
branch: refactor/scaffold-fixtures
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-test-support

# Migrate expert and project scaffolds to the shared fixtures

## Context

T2 centralized the probe copies in `nle-core`/`nle-ffmpeg`/`nle-cli` and
measured a −370-line delta. It deliberately left two larger groups:

- the expert tests (`experts/clip`, `experts/course`): 23 `RawProbe`
  literals, no `testing` dev-dependency yet, so they still hand-build the
  320×240@30 video and audio-only shapes;
- the repeated `Project::new` + `fps` + `video` + `add_asset` scaffold:
  239 occurrences, many in tests that immediately set the same 30 fps /
  320×240 / one-asset shape.

This slice migrates those where the shared builders keep the same data.
Single-line validation/default-state tests stay on `Project::new`; a builder
there would hide the thing under test.

## Acceptance

- [ ] `experts/clip` and `experts/course` dev-depend on `nle-core` with
      `features = ["testing"]`; the normal dependency graph and `Cargo.lock`
      are unchanged.
- [ ] Expert probe literals that match the builder are migrated; distinctive
      shapes (audio-only, odd durations, PCM/format) use the builder options.
- [ ] `Project::new` + fps/video/asset scaffolds in the migrated test files
      use `TestProject`; single-line validation/default-state tests stay.
- [ ] `cargo test --workspace` and the headless build are green; the
      `#[test]` count is unchanged; no assertion is deleted.
- [ ] The net code-line delta against `e6a1f480` is recorded in `## Outcome`.
- [ ] Full `CHECK_SKIP_INSTALL=1 scripts/check.sh` is green.

## Plan

1. Add the `testing` dev-dependency to the two expert crates.
2. Migrate `experts/clip` fixtures (`plan_audio_tests.rs`, `plan_tests.rs`,
   `angles.rs`, `candidate.rs`, the judge/select fixtures) and
   `experts/course/tests/course/fixture.rs`, using `probe_video`,
   `Probe::audio_only`, `.size`, `.duration`, `.format`.
3. Migrate the repeated scaffold in `nle-ffmpeg/src/graph/tests/effects.rs`
   and `compile.rs`, `nle-core/src/edit/tests/*`, and the `nle-cli`
   proxy/preview/TUI tests where the defaults match; leave bare
   `Project::new()` validation tests alone.
4. Measure with `scripts/measure-code.sh`, run the review pass, the full
   gate, then close the ticket with the delta and what remains.

## Outcome

Pending.
