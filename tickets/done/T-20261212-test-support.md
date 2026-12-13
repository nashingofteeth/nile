kind: ticket
status: done
area: tooling
branch: refactor/test-support
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness

# One test-support module per crate instead of copy-pasted fixtures

## Context

Roughly half of the Rust in the tree is tests, and a token/window scan finds
1,989 duplicate 7-line windows. The repeated blocks are fixture construction,
not assertions: `Project::new` + fps + one asset + clips appears independently
in `edit/tests/mod.rs`, `extend.rs`, `graph/tests/effects.rs`,
`proxy/tests/mod.rs`, `tui/tests/*`, and `nle-protocol/tests/common/`.
`probe_report` alone is re-declared in several crates, with the same 320×240
h264 + 48 kHz stereo shape and small duration changes.

The cost is not only lines: a fixture fix (a new required `Clip` field, a
format bump) lands in many places, and the copies drift in subtle ways. The
goal is fewer copies, **not** fewer distinguishing cases: `AGENTS.md`
explicitly warns that a one-item fixture where id == index hides id-vs-index
bugs.

**Measured re-scope.** The shared probe builder is ~300 documented lines and
the probe copies it replaced were ~300, so the net is a few hundred lines,
not the original 2,000 estimate: the 1,989 duplicate windows were mostly
assertion bodies and single-line validation fixtures, not setup. This slice
therefore lands as fixture centralization with a recorded delta; the
project-scaffold and expert-test migrations are a later, separately measured
slice.

## Acceptance

- [x] `cargo test --workspace` is green and the `test result:` totals are
      equal to the T1 baseline (moved tests count; deleted assertions do not).
- [x] `cargo test -p nile --no-default-features` is green.
- [x] The shared builders live behind a non-default `testing` feature in
      `nle-core` (and the equivalents below); the normal dependency graph and
      `Cargo.lock` are unchanged.
- [x] The net line delta against the `b194b192` base is recorded in
      `## Outcome`; the original −2,000 estimate assumed the duplicate
      windows were fixtures, but most were test bodies. A measured,
      documented delta replaces it, and no assertion is deleted to force a
      number.
- [x] The migrated crates have no local `probe_report`/`probe_size`/
      `fake_probe` body left: only the shared `testing` definitions and thin
      one-line wrappers remain. Expert tests are explicitly out of this slice
      (they have no `testing` dev-dependency yet).
- [x] At least one two-asset/two-clip test per battery still uses the
      distinguishing fixture, not the convenience one.

## Plan

1. Add `crates/nle-core/src/testing.rs`:
   `#[cfg(any(test, feature = "testing"))] pub mod testing;` with a `Probe`
   builder (`new`, `duration`, `size`, `rate`, `pix_fmt`, `audio`,
   `stereo_layout`, `format`, `audio_only`, `audio_codec`, `build`),
   `probe_report`/`probe_video`, a `TestProject` builder (`fps`, `video`,
   `asset`, `asset_secs`, `asset_video`, `project`, `project_mut`,
   `into_project`), `clip`/`clip_at`/`gap`, and `without_revision`.
   Feature-gate the module; `nle-core` has `#![warn(missing_docs)]`, so
   document the public surface. Deliberately no named "two clip" fixtures:
   tests keep their own distinguishing cases.
2. Let `nle-ffmpeg` and `nle-cli` dev-depend on `nle-core` with
   `features = ["testing"]`. Dev-dependency feature unification keeps the
   normal build unchanged. `nle-protocol` keeps its own `tests/common`
   fixtures, so it gets no `testing` edge.
3. Migrate the named probe helpers in `nle-ffmpeg` graph, `nle-core`
   edit/project/action/document/expect/report/jobs tests and `nle-cli`
   TUI/proxy/preview/check/import/schedule/transcribe/sheet/migrate tests, then
   the RawProbe literals those tests carried. Keep edits mechanical; do not
   rewrite assertions or merge distinct cases. Expert tests and
   `Project::new` scaffold migration are a later, separately measured slice.
4. Fold `serve_*` duplicate scaffolding (the `Guard(Option<Child>)` and
   `wait_for_socket` blocks) into `crates/nle-cli/tests/common/` — deferred,
   not part of this measured slice.
5. Delete the old local helpers only after every caller moved; let the
   compiler prove it.

**Rust teaching point:** `#[cfg(test)]` versus a feature-gated support module,
dev-dependency feature unification, builder APIs and `impl Default`, and why
sharing setup is not sharing expectations.

## Outcome

Landed on `refactor/test-support` on top of `b194b192`.

**Measured scope**

| Measure | Base `b194b192` | Now `7a48a367` | Delta |
|---|---:|---:|---:|
| crates prod | 57,136 | 57,338 | +202 |
| crates test | 69,163 | 68,591 | −572 |
| crates total | 126,299 | 125,929 | **−370** |

The `#[test]` count is 2,042 at both ends; no assertion was deleted. The net
is −370, not the original −2,000: the probe copies were ~300 lines and the
builder adds ~300 documented lines, while the 1,989 duplicate windows were
mostly assertion bodies and single-line validation fixtures.

**What exists**

- `crates/nle-core/src/testing.rs`, feature-gated by `testing` and
  `#[cfg(test)]`: `Probe` (`duration`, `size`, `rate`, `pix_fmt`, `audio`,
  `stereo_layout`, `format`, `audio_only`, `audio_codec`, `build`),
  `probe_report`/`probe_video`, `TestProject` (`fps`, `video`, `asset`,
  `asset_secs`, `asset_video`, `project`, `project_mut`, `into_project`),
  `clip`/`clip_at`/`gap`, and `without_revision`.
- `nle-ffmpeg` and `nle-cli` dev-depend on `nle-core` with
  `features = ["testing"]`; the normal graph and `Cargo.lock` are unchanged.
  `nle-protocol` keeps its own fixtures (no testing edge).
- Migrated the named probe helpers and the duplicate `RawProbe` literals in
  core/ffmpeg/cli tests; the remaining names are thin one-line wrappers.

**Review pass**

`nile-review` at `d50a959e` found F02.1–F02.4; all fixed:

- F02.1: this Outcome records the measured −370 (the commit body's −335 was
  pre-batch).
- F02.2: removed the unused `nle-protocol` testing dev-dependency.
- F02.3: migrated the last three literals (`sized_project`, two
  `validate.rs` audio-only probes).
- F02.4: the Plan now describes the API that exists, not the `audio_layout`
  knob or named projects that were never built.

**Verified**

- `scripts/check.sh --quick`: 3,453 passed / 0 failed; headless 661.
- Full `CHECK_SKIP_INSTALL=1 scripts/check.sh`: exit 0, `test totals: 3,453
  passed, 0 failed`; headless 661; demo completed.
- `cargo clippy` both feature sets clean; `Cargo.lock` unchanged.

**Not done**

- Expert-test fixtures (23 `RawProbe` literals, no testing dev-dep) and the
  239 `Project::new` scaffolds; a later, separately measured slice.
- `serve_*` duplicate scaffolding (Plan step 4) remains deferred.
- No named `two_clip_project`/`blend_pair` helpers: tests keep their own
  distinguishing cases on purpose.
