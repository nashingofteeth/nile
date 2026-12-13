kind: ticket
status: active
area: docs
branch: feat/docs-cli-parity
parent:
blocked-by:

# Guard the docs against CLI drift

## Context

`README.md` no longer carries the command reference; `docs/cli.md` does, and
the README keeps one paragraph naming where `:` verbs differ from `nile`
verbs. Both are hand-maintained, and nothing checks them against the parser.

The slice that pared the README (`docs/readme-pare`) shipped four real drifts
that a reviewer caught, not a test: `:detect` vs `nile detect-edits`, `:purge`
vs `nile purge-stumps`, missing `nile default`/`nile cache prune`/`nile edit`
flags in the "full" reference, and a "TUI-only" list that was wrong in both
directions.

The grammar battery already knows part of the truth:
`same_flags_parse_identically_in_cli_and_catalog`
(`crates/nle-cli/src/tests/grammar.rs:405`) names `speed` and `remove` as the
two parity exceptions, but it never reads a doc. `COMMAND_HELP`
(`crates/nle-cli/src/tui/keys/command/mod.rs:46`) is the TUI's own list.

## Acceptance

- [x] `cargo test -p nile` gains a docs test that reads `docs/cli.md`, takes
      every `nile <verb>` token inside fenced blocks, and asserts the verb is a
      non-hidden subcommand of `Cli::command()`; a failure names file, line and
      token.
- [x] The same test reads the README command-line paragraph in both directions:
      each `:verb` (`nile verb`) pair's command resolves, and each verb the
      paragraph calls TUI-only is in `COMMAND_HELP` (the line's own `:help`/`:?`
      handled explicitly).
- [x] Feature-aware: under `--no-default-features` the `tui`-gated verbs
      (`edit`, and anything else gated) are skipped, not failed; the suite stays
      green in both feature sets.
- [x] Reverse check: every non-hidden subcommand of `Cli::command()` appears in
      `docs/cli.md` (hidden internals and `help` excluded by name), so a new
      verb cannot ship undocumented.
- [x] The guard is proven: one case feeds a mutated copy with a bogus verb and
      asserts the failure message, so an empty scan cannot pass silently.
- [x] `scripts/check.sh` stays green; no new dependency (hand-rolled token
      scan, per the frozen runtime set).

## Plan

- Put it beside the existing battery in `crates/nle-cli/src/tests/grammar.rs`;
  it already builds `Cli` and documents the `speed`/`remove` exceptions.
- Read the docs with
  `include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../docs/cli.md"))` so
  the test is hermetic and needs no cwd.
- Scan fenced blocks line by line for the literal `nile ` prefix, take the next
  `[a-z][a-z0-9-]*` run, dedupe. Prose that says "nile" as the product name is
  outside the fences, so it cannot pollute the set; the README paragraph is
  scanned by its explicit `:verb` (`nile verb`) pair shape instead.
- Build the subcommand set once from `Cli::command().get_subcommands()`;
  `#[cfg(feature = "tui")]` supplies the skip list for `edit`. `nile project`
  and `nile edit` are real commands even though a stale binary may not know
  them — judge from the enum, never from `--help` output of an installed build.
- Keep `COMMAND_HELP` the TUI source of truth; if `help`/`?` should be checked
  too, add them to `COMMAND_HELP` rather than growing an allowlist.

## Outcome

One commit over `ff0ad484`: `crates/nle-cli/src/tests/docs_grammar.rs` (seven
tests). It reads the existing `tui::COMMAND_HELP` test re-export; no production
code changed.

- `docs_cli_fenced_commands_are_real_subcommands` scans only fenced blocks for
  `nile <verb>` and compares against the visible `Cli::command()` set; a miss
  names file, line and token. It requires more than ten distinct verbs, so an
  empty scan fails.
- `a_mutated_docs_copy_names_the_bogus_verb_and_line` appends `nile bogus-verb`
  and asserts the error names the token and the exact computed line.
- `comments_and_words_around_nile_are_ignored` proves `# nile …` comments and
  `juvenile project` do not become verbs.
- `the_reverse_check_requires_a_whole_word` proves `nile import-edl` does not
  satisfy `nile import`.
- `every_visible_subcommand_is_documented` reverse-checks every visible
  subcommand in `docs/cli.md` by whole-word token (hidden internals and `help`
  excluded).
- `the_readme_paragraph_matches_the_cli_and_tui` resolves the seven expected
  `:verb` (`nile verb`) pairs, fails if one annotation is lost, and checks the
  TUI-only list against `COMMAND_HELP` **in both directions** (a help-only
  entry must be in the README list); `:help`/`:?` stay outside that list.
- `command_help_entries_parse_the_shorthand` covers `trim-in|out` so the
  reverse TUI set is not polluted by the shorthand.

Headless skips the `tui`-gated `edit`; both feature sets run the same tests.
No dependency; the docs are compiled in with `include_str!`.

Verified: seven tests in both feature sets, both clippy gates, and the quick
gate (**3,574 passed**, 2,903 default / 671 headless).
