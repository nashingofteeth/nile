kind: plan
status: done
area: tooling
branch:
parent:
blocked-by:

# Parity-locked code reduction: fewer lines, smaller API, same behaviour

## Context

Measured on `main` at `99893a7d` (2026-12-12), using the line-budget
definition (blank and `//` lines excluded):

| Crate | Code lines | Notes |
|---|---:|---|
| `nle-cli` | 68,140 | 90 TUI files, 33 `cmd/`, 17 `serve/`, 15 `preview/` |
| `nle-core` | 42,368 | 100 prod files, tests inline |
| `nle-ffmpeg` | 6,531 | |
| `nle-protocol` | 4,898 | |
| `nle-expert-kit` | 1,826 | |
| **Total** | **123,763** | 494 `.rs` files, 2,019 `#[test]` attributes |

Raw `wc -l` is 148,676; roughly half of all Rust is tests. No file is over
the 800-line budget and `scripts/line-budget.txt` has no Rust exceptions, so
"shrink the big files" is already done. The audit queue, the action catalog,
the one-session rule and the golden fixture harness are all in place. This is
a mature tree, not an accidental one.

T1 (`T-20261212-code-parity-harness`) re-measured `main` after fixing the
test-file classification: **56,656 production / 68,403 test** lines in
`crates/` (125,059 total), 696 `pub` items in `nle-core`, 32
`allow(dead_code)`. Use `scripts/measure-code.sh` and the `scripts/parity/`
goldens as the baseline for T2–T6; the table below is the older
`99893a7d` snapshot kept for history.

**Therefore the honest ceiling is modest.** Removing features or tests would
violate parity. A credible target is **3–6% fewer code lines** plus a smaller
public/dead-code surface and one fewer hand-maintained grammar. Anything
advertised as a 20% cut would be either deleted behaviour or churn.

### Where the reducible complexity actually is

| Finding | Evidence | Kind |
|---|---|---|
| Two hand-maintained argument grammars | `to_action` is ~440 lines (`cmd/mod.rs:107`); `action/parse/` is 1,632 lines; `cli/` is 1,458 lines; `tests/grammar/flags.rs` exists only to catch drift | structural |
| Test scaffolding is copy-pasted | 1,989 duplicate 7-line windows (heuristic); repeated `Project::new` + fps + asset + clip builders in `edit/tests/mod.rs`, `extend.rs`, `graph/tests/effects.rs`, `proxy/tests/mod.rs`, `tui/tests/*` | mechanical |
| Test-only methods sit in production `Session` | `apply`, `undo`, `redo`, `can_undo`, `can_redo`, `edit_tracks` are `#[allow(dead_code)]` in `session/edit.rs` and keep a larger API alive | dead surface |
| Headless build compiles dead monitor code | 8 × `#[cfg_attr(not(feature = "tui"), allow(dead_code))]` on `preview`, `proxy`, `keyframes`, `filmstrip`, `thumbnails`, `waveform` (`main.rs`) | feature gating |
| 40 `#[allow(dead_code)]` total | `grep -c` | dead surface |
| `*_on` twins | 36 `_on` edit ops, each with a plain first-video-track wrapper | API shape |
| Small repeated blocks in production | `serve/sequences.rs` repeats the same event/reply block 5×; `edit/history/apply.rs` repeats the directional apply shape 6× | local dedupe |
| Largest functions | `main` 475, `to_action` 440, `sequence_command` 405, `check_subject_in_frame` 364, `compile_multi_track` 351, `normal_key` 345, `run_action` 304 | review targets, not automatic splits |

**What is already good and must not be "simplified":** the crate boundaries,
the `Action` catalog + exhaustive `run_action`, the `Session` direct/remote
split, the decide/apply pairs, and the golden fixtures. They are the parity
mechanism. Refactors must strengthen them, not replace them.

### Parity contract (what "same behaviour" means here)

1. **CLI:** every command, subcommand, flag, `--help` line, output line and
   exit code is unchanged.
2. **`:cmd`:** every verb, flag, default, validation error and notice is
   unchanged.
3. **TUI:** every key, mode, hint and notice is unchanged.
4. **Wire:** `nle_protocol::Call`/`Reply`, method names, JSON shapes and
   `RpcError` codes are unchanged.
5. **State:** project v26 / history v29 and the `.nile/` layout are unchanged;
   no write-path edits.
6. **Renders:** the single-track concat path stays byte-identical; the
   `fixtures/expected/*` golden show and `demo.sh` still pass.
7. **Tests:** no assertion is deleted to make a refactor fit; the test count
   is equal or higher.

## Ticket shape

This plan parents six tickets:

| Slice | Ticket | Blocked by |
|---|---|---|
| T1 parity harness | `T-20261212-code-parity-harness` | — |
| T2 test support | `T-20261212-test-support` | T1 |
| T2b expert/scaffold fixtures | `T-20261212-scaffold-fixtures` | T2 |
| T3 dead surface + API | `T-20261212-api-surface` | T1 |
| T4 CLI/`:cmd` schema | `T-20261212-cli-cmd-schema` | T1, T3 |
| T5 edit twins | `T-20261212-edit-twins` | T1, T2 |
| T6 ratchet | `T-20261212-complexity-ratchet` | T1–T5 |

Each is its own branch, worktree, review and merge; a flat ticket would
either bundle six branches or hide partial landings. Only T1 is claimed
first; the rest become claimable as their blockers close.

## Plan

One slice per branch/worktree (`refactor/<slice>`), each independently
reviewable and mergeable. T1 must land before any code change. T4 is
committed; its spike chooses the *shape*, not whether it happens.

### Slice 1 — freeze the parity surface, then measure (`T1`)

**Files:** new `scripts/parity.sh`, `scripts/parity/*.expected`,
`crates/nle-cli/src/tests/grammar/` (snapshot test),
`crates/nle-protocol/tests/` (catalog snapshot), `scripts/measure-code.sh`.

1. Capture the recursive `nile --help` tree (every subcommand), the `:help`
   text, and the protocol catalog (`Call`/`Reply` names and JSON samples)
   into checked-in golden files. Add a test that regenerates them and diffs.
2. Add a read-only `scripts/measure-code.sh` that prints per-crate code
   lines, test lines, `pub` item count, `allow(dead_code)` count, largest
   functions and the `line-budget` result. Record its output in the ticket.
3. Record the current gate totals (`scripts/check.sh`) once.

**Acceptance:** the snapshots pass on `main`; changing one flag or one help
string fails the snapshot test; the measurement script runs with no writes.

**Rust teaching point:** golden files as an executable contract
(`include_str!`, normalized `serde_json::Value`, `assert_eq!`), and why a
snapshot beats a prose promise.

**Risk:** low. This is the safety net, not a refactor.

### Slice 2 — one shared test-support module per crate (`T2`)

**Files:** new `crates/nle-core/src/testing.rs` (feature-gated), a small
`nle-ffmpeg`/`nle-cli` counterpart, then the duplicated fixtures.

1. Add `#[cfg(any(test, feature = "testing"))] pub mod testing` to
   `nle-core`, behind a non-default `testing` feature that cross-crate
   tests enable through a dev-dependency. It exposes builders, not hidden
   state: `TestProject::new().fps(30).video(320, 240)`, `probe_report`,
   `clip(id, asset, in, out)`, `two_clip_project()`, `blend_pair()`.
2. Replace the ad-hoc copies in `edit/tests/mod.rs`, `extend.rs`,
   `graph/tests/effects.rs`, `proxy/tests/mod.rs`, `tui/tests/*`,
   `nle-protocol/tests/common/`. Keep every assertion and every
   distinguishing case (the two-asset rule in `AGENTS.md`).
3. Fold the repeated `Guard`/`wait_for_socket` blocks in `serve_*` test
   binaries into `tests/common/`.

**Target:** −2,000 to −4,000 test-scaffolding lines; test count unchanged;
no test weakens its fixture (a one-item fixture where id == index is still a
bug; keep the distinguishing case).

**Rust teaching point:** `#[cfg(test)]` versus a feature-gated support
module; dev-dependency feature unification; builders and `impl Default`;
why "tests share a builder" is not the same as "tests share an assertion".

**Risk:** low-medium (mechanical, large diff). Start after the in-flight
`feat/transcribe-ranges`, `feat/vertical-reframe`, `fix/derive-preset-pin`
and `fix/external-media-probes` branches merge, or rebase over them.

### Slice 3 — retire test-only production surface and shrink the API (`T3`)

**Files:** `crates/nle-cli/src/session/edit.rs`, `main.rs`,
`crates/nle-core/src/lib.rs` + module exports, `analysis/sidecar.rs`.

1. Move the direct-only `Session` methods used only by tests into a
   `#[cfg(test)]` extension block or the test-support module. Delete the
   six `#[allow(dead_code)]` on production code.
2. Split the headless cache-prune entry points out of `preview`/`proxy`/
   `keyframes`/`filmstrip`/`thumbnails`/`waveform`, then gate those modules
   on `feature = "tui"` and delete the eight `cfg_attr(not(tui), allow(...))`
   lines. The headless build should be smaller and warning-clean without
   allowances.
3. Audit `nle-core`'s 694 `pub` items against cross-crate callers. Demote
   or delete re-exports in `lib.rs` that no crate names; keep deliberate
   public API documented. Same for `nle-ffmpeg`.
4. Remove remaining `#[allow(dead_code)]` that only exist for old
   direct-only paths; keep the ones a real cfg path needs, with a comment.

**Target:** `allow(dead_code)` ≤ 10; no `cfg_attr(not(feature = "tui"))`
allowances; a smaller documented `nle-core` API; −150 to −400 production
lines and a faster headless build.

**Rust teaching point:** `pub(crate)`/`pub(super)` as design tools;
dead-code warnings as feedback rather than noise; feature gating and the
`--no-default-features` build; the difference between "public for tests" and
"public API".

**Risk:** low, but the API demotion needs care: `nle-core` is also read by
experts and docs.

### Slice 4 — one argument schema for CLI and `:cmd` (`T4`)

**Files:** `crates/nle-core/src/action/parse/*`, `crates/nle-cli/src/cmd/mod.rs`,
`crates/nle-cli/src/cli/*`, `crates/nle-cli/src/tests/grammar/*`.

1. **Spike (1–2 days) to choose one of three shapes:**
   - **A (preferred):** one `ActionSpec` table (verb, flag, value kind,
     requiredness, default, constructor); both front-ends fill a plain
     `ArgBag`, and `ActionSpec::build` validates and constructs. Clap `Cmd`
     stays the help/usage schema, so help text and exit codes do not move.
   - **B:** generate `to_action` from the `:cmd` tables, keeping the current
     per-action validators as the shared body.
   - **C:** generate both from the table, including the clap schema only if
     the help snapshot stays byte-identical.
2. Implement the chosen shape. The non-negotiable outcome is **one source of
   truth for every flag**: a new flag must not require edits in two
   mappings. Keep clap `Cmd` if it is the cheaper schema; a mechanical
   `Cmd` → `ArgBag` adapter is acceptable.
3. Run the existing `flags.rs` parity test plus the new footprint test.
   Compare generated versus hand-written error strings for every invalid
   case the tests already cover, and diff the T1 snapshots.
4. If shape A's generic layer exceeds the code it removes, fall back to B
   or C rather than abandoning the slice; record why in `## Outcome`.

**Target:** −400 to −900 lines; one source of truth for flags instead of two.

**Rust teaching point:** declarative macros as code generation; `macro_rules!`
visibility/order; table-driven parsing; `FromStr`/`ValueEnum`; exhaustive
matches that make a new action a compile error; when a macro is *worse* than
duplication.

**Risk:** medium-high (user-visible strings). Do it after T1–T3, on a clean
`main`, and prove parity with snapshots before touching a second verb.

### Slice 5 — collapse the `*_on` edit twins (`T5`, optional)

**Files:** `crates/nle-core/src/edit/**`.

1. Measure first: the 36 plain wrappers are 3–8 lines each, so the ceiling
   is ~200 lines. Try one forwarding macro
   (`first_video_track!(trim_in, trim_in_on, …)`) on the trim/clip families
   and see whether it reads better than the explicit wrappers.
2. Keep the `_on` names and the tracked-index rule (`AGENTS.md`). If the
   macro obscures the signature or the docs, drop the slice.

**Target:** −100 to −250 lines, or a recorded "not worth it".

**Rust teaching point:** forwarding macros versus explicit wrappers;
monomorphization versus macro expansion; explicit API surface as
documentation.

**Risk:** low value, low risk. Do not let it expand.

### Slice 6 — prevent regrowth (`T6`)

**Files:** `scripts/line-budget.sh` (or a sibling
`scripts/complexity-budget.sh`), `scripts/check.sh`, `docs/rust-notes.md`.

1. Add a ratchet for what line count misses: max function length (e.g.
   current worst + small margin, only lowered), max public items per file,
   and max `allow(dead_code)` per crate. Grandfather the current numbers,
   never raise them.
2. Wire it into `scripts/check.sh` after `line-budget.sh`, and document the
   one-line reason. Keep the script dependency-free (awk + git).
3. Add the "why" to `PLAN.md`/`docs/history.md` when the slices land.

**Target:** ~100 script lines; no production change; the gate fails on a
synthetic 121-line function or a raised allowance.

**Rust teaching point:** shape rules as tests; ratchets instead of big-bang
cleanups; what clippy's `too_many_lines` can and cannot see.

**Risk:** low. A noisy gate is worse than no gate; tune once on `main`.

## Sequencing

1. T1 (safety net + baseline) — must be green on `main` first.
2. T2 (test scaffolding) — biggest low-risk line win; after in-flight
   branches merge.
3. T3 (dead surface + API) — small diff, big clarity; can run parallel to
   T2 with a separate worktree.
4. T4 (grammar) — only on a clean `main`; spike first.
5. T5 (twins) — optional, after T4 decides.
6. T6 (ratchet) — last, with the final measured baseline.

**Kill criteria:** T4 is committed, so it is not cancellable; if shape A's
generic layer cannot pay for itself, it falls back to B or C. T5 is the only
droppable slice: skip it if the forwarding macro obscures the edit signatures
or saves under 100 lines. If T2 + T3 land less than 1.5% net, still finish T4
and T6, then close the plan and say so in `PLAN.md` rather than inventing
further churn.

## Acceptance

- [x] `scripts/parity.sh` snapshots are committed and green; a deliberate
      one-flag or one-help-line change fails the test.
- [x] `scripts/check.sh` is green on `main` (full gate), including
      `cargo clippy --no-default-features`, `cargo doc`, and the golden
      fixture harness; test totals are equal to or higher than the baseline
      recorded in T1.
- [x] `fixtures/expected/{project.json,monitor.edl,frames.txt}` and
      `demo.sh` are unchanged; project v26 / history v29 are untouched.
- [ ] Total code lines are down ≥3% against the T1 baseline; no Rust file
      exceeds the line budget; `line-budget.sh --update` only lowers.
- [x] `#[allow(dead_code)]` ≤ 10 and no
      `cfg_attr(not(feature = "tui"), allow(dead_code))` remains.
- [x] Every remaining `pub` item in `nle-core`/`nle-ffmpeg` has a
      cross-crate caller or a documented reason to be public.
- [x] No new runtime dependency; `Cargo.lock` is unchanged (a dev-only
      `testing` feature is allowed).
- [x] Each child ticket has a `## Outcome` with the commit range, measured
      delta, what was not done and the next decision; `docs/history.md`
      records the landing.

## Non-goals

- Deleting features, commands, verbs, keys or wire methods.
- Deleting or weakening tests to hit a line target.
- Changing the project/history format, save-time clamps or write paths.
- Replacing the action catalog, the one-session rule, the crate layout or
  the decide/apply split.
- Rewriting the TUI or the render graph for style.

## Outcome

Closed after T6. Landed: T1 `ba928aaa` (parity harness, baseline 56,656
production / 68,403 test); T2 `42925552` + T2b `6ab0bbda` (**−677**);
T3 `e44d3932` (**−28** production, four `dead_code` attributes, 44 uncalled
root re-exports gone); T4 `51d48612` (**−403** production, `to_action` gone);
T5 **dropped** (22 wrappers / 114 lines, a macro would save under 100);
T6 `b321b225` (43-entry function/pub/allow ratchet).

Final `crates/`: **56,964 production / 68,363 test** lines versus T1's
56,656 / 68,403. The reduction slices removed **1,108** lines in their own
bases, but sibling 2026-12-12 tickets (preset pin, media probes, transcribe
ranges, vertical reframe, visual cache) landed between T1 and T2, so the
tree-wide −3% target is **not** met; per the kill criteria the plan closes
here rather than adding slices. T6 freezes the remaining shapes.

Verification: full gate **3,454 passed** (2,803 default / 651 headless);
parity snapshots byte-identical; clippy (both feature sets) and rustdoc green;
`allow(dead_code)` four attributes and no `cfg_attr(not(feature = "tui"), …)`;
`Cargo.lock` unchanged and only the dev-only `testing` features added.

Not done: no further line reduction; module-level `pub` items were left alone.
Next decision: none for this plan — the remaining roadmap tickets in
`PLAN.md` are separate work.
