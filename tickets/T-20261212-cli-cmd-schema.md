kind: ticket
status: active
area: tooling
branch: refactor/cli-cmd-schema
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness, T-20261212-api-surface

# One argument schema for CLI and `:cmd`

## Context

Every edit-shaped command has two hand-written mappings:

- the CLI: clap `Cmd` in `crates/nle-cli/src/cli/` plus `to_action` in
  `crates/nle-cli/src/cmd/mod.rs` (~440 lines), which validates and builds an
  `Action`;
- the TUI: the `:cmd` parser in `crates/nle-core/src/action/parse/` (1,632
  lines including tests), which tokenizes with the shared `Flags` type and
  runs per-verb validators.

`crates/nle-cli/src/tests/grammar/flags.rs` exists because the two drift: it
pins every clap option on its verb and cross-parses bools through `:cmd`.
The parity test is good, but it is a symptom. A new flag currently needs
edits in two places, and the error strings are maintained twice.

This ticket makes the flag definitions data and keeps one implementation of
each validation. It is committed; the spike chooses the shape.

## Acceptance

- [x] The T1 CLI-help, `:cmd` and wire snapshots are byte-identical before
      and after.
- [x] `crates/nle-cli/src/tests/grammar/flags.rs` stays green, and a new
      footprint test introspects clap (`Cli::command()`) to prove that every
      catalog flag on every action verb is declared in the shared schema and
      vice versa. Adding a flag to clap alone fails that test.
- [x] Every invalid-case error string currently covered by tests is covered
      by an assertion against the *shared* builder, not a hand-written
      per-front-end branch.
- [x] Net code lines are down ≥400 against the T1 measurement. If the chosen
      shape cannot reach that, fall back to a smaller shape and record why.
- [x] `cargo test --workspace` and `scripts/check.sh` are green.
- [x] No new runtime dependency; no clap in `nle-core` (the crate layering
      stays `nle-core` = data/parse, `nle-cli` = clap adapter).

## Plan

1. **Spike (1–2 days) on one verb family, e.g. `trim-in`/`trim-out`/`split`.**
   Try shape A: a `Spec` row per action (`verb`, flag, value kind,
   requiredness, default, constructor) in `nle-core`; both front-ends fill
   an `ArgBag` (`Vec<(name, Option<String>)>` or a typed map); one
   `build(&ArgBag, ParseDefaults)` validates and constructs the `Action`.
2. If A's generic layer is heavier than the duplicated code, try B: keep the
   existing `:cmd` validators and generate only `to_action` from their
   tables. If B still needs two edits per flag, try C: generate the clap
   `Cmd` too, but only if the help snapshot stays byte-identical.
3. Implement the winner across every catalog verb. Keep clap `Cmd` as the
   help/usage source unless C proved safe; a mechanical `Cmd` → `ArgBag`
   adapter is acceptable and small.
4. Delete the now-unused per-verb CLI validation, keep the process/query
   commands (`import`, `export`, `detect-edits`, `probe`, …) on their current
   path — they are not catalog actions and are explicitly allowlisted in
   `flags.rs`.
5. Add the footprint test. Prefer clap introspection over string parsing:
   walk `Cli::command()` to collect `(verb, flag)` pairs, compare with the
   schema's table. Include the `:cmd` spellings (`remove` ↔ `:delete`) as
   explicit aliases, not implicit inference.
6. Diff the T1 snapshots, then the full gate, before opening the next verb.

**Rust teaching point:** declarative macros as code generation; `macro_rules!`
visibility/order; table-driven parsing; `FromStr`/`ValueEnum`; exhaustive
matches that make a new action a compile error; when a macro is worse than
duplication.

## Outcome

**Shape A.** After the trim/split spike validated the parser, the whole CLI
routes catalog verbs through it:

- `nle-core`: `split_args` is now `tokenize → collect`, and `parse_tokens`
  takes an already-split argv (the shell has done the work) and runs the same
  `parse_verb`. `collect` honours the `--` sentinel (rest positional). The
  CLI's check-flag-without-`--expect` refusal and the source-note inert
  `--track`/`--at`/`--to` contract moved into the annotation builder, so both
  front-ends share them; gap `--frames` now parses as `i64` so a negative keeps
  the clear "at least one frame" message.
- `nle-cli`: `main` reads its argv once, keeps clap for the surface
  (`Cli::command()` help/usage is untouched), and `catalog_action` strips the
  global `--project`/`-p` before calling `parse_tokens`. `to_action` (≈440
  lines) and `cli_target`/`cli_edge`/`cli_seg_range` are deleted; `remove` and
  `speed` keep a ten-line typed adapter because their CLI positional order
  differs from the `:` spelling. The `Cmd` variants stay for clap's help.
- Tests: the reachability and mapping tests now drive argv through
  `catalog_action`; added `--project` stripping and `--` sentinel cases.
  `tests/grammar/flags.rs` keeps its clap introspection: every option on an
  action verb must be pinned through the shared parser (bools cross-parsed),
  so a clap-only flag still fails. Invalid-case strings are asserted against
  `catalog_action`/`parse`, not a second front-end branch.

Measured against `5799035c` (crates): production **57,367 → 56,964 (−403)**,
raw −555, test −181. That clears the ≥400 bar. Help snapshots, `:cmd` and the
wire catalog are byte-identical (`scripts/parity.sh`); both clippy gates and
rustdoc are clean; the full gate (release + demo) reports 3,454 passed (2,803
default / 651 headless).

Review follow-ups (all fixed):

- `action_tokens` stops stripping `-p`/`--project` at the `--` sentinel, so
  `annotation retitle 1 -- -pfoo` is text again.
- A source note validates (but ignores) `--track`; `--at`/`--to` reach
  `finish` as stray flags, restoring the pre-T4 refusal.
- `transition --frames` is `i64` and `--percent` a plain `f64`, so
  `--frames -1`, `--percent 5.` and `--percent 1e3` behave as clap accepted
  them.
- The footprint test gained its reverse half: it scans the parser sources for
  every flag literal and fails on a parser-only flag (`rate` is the documented
  `:speed --rate` alias); `flags.rs` also covers the `--` sentinel through
  `catalog_action`.

Not done/next: T5 is optional; T6 owns the ratchet. The one full-gate run
that failed hit a pre-existing `serve_analysis` parallelism flake (passes 3/3
in isolation and on the rerun), unrelated to this slice.
