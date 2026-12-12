kind: ticket
status: done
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

- [x] `experts/clip` and `experts/course` dev-depend on `nle-core` with
      `features = ["testing"]`; the normal dependency graph and `Cargo.lock`
      are unchanged.
- [x] Expert probe literals that match the builder are migrated; distinctive
      shapes (audio-only, odd durations, PCM/format) use the builder options.
- [x] `Project::new` + fps/video/asset scaffolds in the migrated test files
      use `TestProject`; single-line validation/default-state tests stay.
- [x] `cargo test --workspace` and the headless build are green; the
      `#[test]` count is unchanged; no assertion is deleted.
- [x] The net code-line delta against `e6a1f480` is recorded in `## Outcome`.
- [x] Full `CHECK_SKIP_INSTALL=1 scripts/check.sh` is green.

## Plan

1. Add the `testing` dev-dependency to the two expert crates.
2. Migrate `experts/clip` fixtures (`plan_audio_tests.rs`, `plan_tests.rs`,
   `angles.rs`, `candidate.rs`, the judge/select fixtures) and
   `experts/course/tests/course/fixture.rs`, using `probe_video`,
   `Probe::audio_only`, `.size`, `.duration`, `.format`.
3. Migrate the repeated scaffold in `nle-ffmpeg/src/graph/tests/effects.rs`,
   `compile.rs` and `effects_audio.rs`; the `nle-core/src/edit/tests/*` and
   `nle-cli` proxy/preview/TUI scaffolds were deferred after the pattern
   matched only one further site.
4. Measure with `scripts/measure-code.sh`, run the review pass, the full
   gate, then close the ticket with the delta and what remains.

## Outcome

Landed on `refactor/scaffold-fixtures` on top of `e6a1f480` (the T2 branch).

**Measured scope**

| Measure | Base `e6a1f480` | Now `24fb17c8` | Delta |
|---|---:|---:|---:|
| all Rust prod | 81,420 | 81,485 | +65 |
| all Rust test | 92,539 | 92,167 | −372 |
| **total** | 173,959 | 173,652 | **−307** |

The `#[test]` count grew by 3 (two builder guards and one course no-stream
guard); no assertion was deleted.

**What exists**

- `experts/clip` and `experts/course` dev-depend on `nle-core` with
  `features = ["testing"]`; the normal graph and `Cargo.lock` are unchanged.
- ~19 expert `RawProbe` literals replaced with `Probe` (video, audio-only,
  PCM, duration); the course fixture keeps its unknown-shape and no-stream
  cases.
- The repeated `Project::new` + fps + canvas + `add_asset` scaffold in the
  ffmpeg graph tests uses `TestProject`; 14 sites.
- Builders gained integer fps parsing, `sample_rate`/`channels` that create
  the audio stream they address, `bare()` for an empty probe, and
  `Deref`/`DerefMut` to `Project`. Builder methods are `with_fps`,
  `with_canvas` and `add_media*` so they cannot shadow `Project` accessors.

**Review pass**

`nile-review` at `c08546bf` found F01.1–F01.4; all fixed:

- F01.1: `probe(false, false)` is empty again via `Probe::bare`, with a
  course guard test.
- F01.2: this Outcome and the acceptance boxes.
- F01.3: renamed the builder methods so `Deref` cannot shadow `Project`;
  recorded the gotcha in `docs/rust-notes.md`.
- F01.4: audio setters create the stream they address, with unit tests.

**Verified**

- `scripts/check.sh --quick`: 3,456 passed / 0 failed; headless 661.
- Full `CHECK_SKIP_INSTALL=1 scripts/check.sh`: exit 0, `test totals: 3,456
  passed, 0 failed`; headless 661; demo completed.
- `cargo clippy` both feature sets clean; `Cargo.lock` unchanged.

**Not done**

- The `nle-core/src/edit/tests/*` and `nle-cli` proxy/preview/TUI scaffolds;
  the regex matched only one further site, so they remain for a later slice.
- The remaining expert/simple probe literals in `Project::new` default-state
  tests are intentionally left alone.
