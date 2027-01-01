kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Searchable `:help` and command palette

## Context
`COMMAND_HELP` is the single help source and `:help` prints the whole list
(`README.md`); `:cmd` is the CLI grammar and actions share one catalog. As the
verb set grows, finding a command or remembering an option means reading a long
list or the README. A filterable palette should be derived from the same
catalog/help data, never a second hand-maintained table.

## Acceptance
- [ ] `:help QUERY` (and/or `:commands QUERY`) filters the single help source
      by command name/summary/aliases, case-insensitive with deterministic
      ranking (prefix > substring, alphabetical tiebreak), and prints matching
      syntax lines; no match prints a clear message.
- [ ] TUI palette opens from a documented binding or `:commands`, lists
      filtered catalog entries as you type (`j`/`k`/arrows, Backspace, Esc),
      and Enter either runs the verb prefill (arg-required verbs place it on
      the command line rather than guessing args) or completes the command
      name; render/behaviour tests use the existing command-capture pattern.
- [ ] All help text still comes from `COMMAND_HELP`/catalog parity tests: a
      new action without a help row fails the existing parity guard, and the
      palette cannot list an entry that `:cmd` would not parse.
- [ ] Search is pure and locale-independent (lowercase/ASCII fold rules
      documented; unicode text does not panic), tested with empty query,
      punctuation, and long input.
- [ ] Tests: filter unit tests, TUI render tests with `TestBackend`, command
      grammar parity tests, README/`docs/cli.md` mention; `scripts/check.sh`
      green.

## Plan
- Build palette rows from the same table that backs the frozen help and CLI
  schema (`T1` parity harness), so the guard stays the source of truth.
- Keep the overlay stateless and separate from edit session state, following
  the existing snapshot-panel pattern.
- Rust concept to teach: derived catalogs (one data table, multiple views)
      and avoiding duplicated command metadata.

## Outcome
