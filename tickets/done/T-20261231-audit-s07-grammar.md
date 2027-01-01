kind: ticket
status: done
area: tooling
branch: fix/audit-s07-grammar
parent:
blocked-by:

# Fix S07 grammar doc drift and derive grammar guard inputs

## Context
The 2026-12-31 S07 audit of the shared CLI/`:cmd` grammar found five issues:
- F07.1: `every_parse_verb_is_listed_in_command_help` hardcodes 21 verb names
  instead of deriving them from `parse_verb`; it omits `link`, `unlink` and the
  hidden `add-linked` arm, so a new verb can stay out of `COMMAND_HELP` with
  tests green.
- F07.2: `the_shared_parser_reads_only_flags_clap_declares` scans a hardcoded
  list of 13 `include_str!` parser files, so a new `parse/<verb>.rs` module
  declared in `parse/mod.rs` escapes the reverse flag check.
- F07.3: `ExpectArgs::min_coverage` documents a subject-box frame fraction
  instead of the `words_complete` coverage it actually feeds.
- F07.4: `annotation.rs` and `effect.rs` still claim clap and `:cmd` both
  construct the argument structs and call the builders, though clap now parses
  only the surface and catalog verbs route through the shared parser.
- F07.5: the `opt_i64` doc block is attached to `default_segment_id`, whose own
  doc describes the wrong function, while `opt_i64` has no doc.

## Acceptance
- [x] F07.1: `every_parse_verb_is_listed_in_command_help` derives every
      `parse_verb` arm from `parse/mod.rs`, covers `link`/`unlink`, and
      requires every canonical parse verb to be in `COMMAND_HELP` or explicitly
      listed as hidden (with `add-linked` hidden/exempt).
- [x] F07.2: the reverse parser scan derives its source set from
      `action/parse/*.rs`, and a guard test pins that set to the module
      declarations in `parse/mod.rs`.
- [x] F07.3: `ExpectArgs::min_coverage` documents the words-complete meaning
      and that only `words_complete` owns it.
- [x] F07.4: `annotation.rs` and `effect.rs` docs say clap only parses the
      surface and the shared `:cmd` parser constructs the args, with no stale
      clap-plus-cmd claims left in `parse/*.rs`.
- [x] F07.5: `default_segment_id` and `opt_i64` each carry their own docs.
- [x] Focused docs_grammar/grammar and core parse tests pass; clippy, fmt,
      line/complexity/doc budgets, standards, tickets and `git diff --check`
      pass; quick gate left to the primary session after merge.

## Plan
- Derive parse verbs from the `parse_verb` match arms in `parse/mod.rs` and
  check canonical verbs against `COMMAND_HELP`, with an explicit hidden list
  pinned to clap's hidden flag.
- Read `action/parse/*.rs` from disk for the reverse flag scan and add a test
  asserting the scanned files equal `parse/mod.rs` module declarations.
- Correct the stale `min_coverage`, arg-builder, and helper doc comments.
- Run focused and structural checks, then close the ticket.

## Outcome
- Branch `fix/audit-s07-grammar`, base `d3fc1b72`; commits `9685bc11` (claim),
  `24f04c0f` (core parser docs), `e949e78a` (derived grammar guards), plus
  this ticket-close commit.
- F07.1: `every_parse_verb_is_listed_in_command_help` now extracts the match
  arms from `parse_verb` in `parse/mod.rs`, treats the first spelling of each
  arm as the canonical verb (24 verbs, including `link` and `unlink`), and
  asserts each canonical verb is in `COMMAND_HELP` unless explicitly listed in
  `HIDDEN_PARSE_VERBS`; `add-linked` is hidden/exempt, the hidden list is
  pinned to clap's hidden subcommand flag, and aliases are refused as help
  entries of their own.
- F07.2: the reverse flag scan reads every `action/parse/*.rs` source from disk
  instead of a fixed `include_str!` list, and
  `the_shared_parser_scan_covers_every_parse_module` pins the scanned files
  (13: `mod.rs` plus 12 declared modules) to `parse/mod.rs`'s `mod` lines.
- F07.3: `ExpectArgs::min_coverage` now documents `words_complete`: with a
  transcript, fraction of relevant words that must be whole; without one,
  fraction of checked frames that must carry audio; owned by `words_complete`
  only.
- F07.4: `annotation.rs` module/`AnnotationAddArgs`/`ExpectArgs` docs and the
  `--expect` usage comment plus `effect.rs` `EffectArgs` docs now say clap
  only parses the CLI surface and the shared `:cmd` parser builds the args
  (the TUI effect forms also build `EffectArgs` and call `effect_from_args`).
  No other stale clap-plus-cmd claim remains in `parse/*.rs`.
- F07.5: `default_segment_id` documents `--clip` segment ids and `opt_i64` owns
  the signed-count doc (now also name-checking `--frames`).
- Verification observed: focused `nile --bin nile tests::docs_grammar` 8
  passed, `tests::grammar` 21 passed (including both shared-parser guard tests),
  `nle-core --lib action::tests::parse` 45 passed; default and headless
  `cargo clippy --locked --all-targets -- -D warnings` pass; `cargo fmt --all
  --check` passes; `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`
  passes; `line-budget` ok, `complexity-budget` ok (20 entries), `doc-budget`
  ok (31 docs, 4684 lines), `standards` ok (434 rules: 408 enforced, 0
  enforceable, 0 code-shape, 26 rationale), `tickets.sh check` and `git diff
  --check` pass.
- Not done: quick gate (`scripts/check.sh --quick`) not run per slice
  instruction; pending the primary session after merge.
- Review follow-up (commit `c6b72e5a`, plus this ticket note):
  - F01.1: `parse_verb_clauses` no longer reads only single-line quoted arms;
    `parse_verb_clauses_from_src` scans the match body across rustfmt-wrapped
    multiline patterns, skips block/expression bodies (including nested
    matches and strings/comments), extracts every quoted alias, requires an
    explicit `other` fallback, and returns an error on unexpected non-quoted
    arm shapes instead of skipping them. `every_parse_verb_is_listed_in_command_help`
    now requires at least the current 24 verbs (still including `link`/`unlink`)
    and new synthetic tests pin multiline arms, nested bodies, non-quoted arm
    refusal and missing-fallback refusal.
  - Review-fix verification observed: `nile --bin nile tests::docs_grammar`
    10 passed; default and headless clippy pass; `cargo fmt --all --check`,
    `line-budget`, `complexity-budget` (20 entries), `doc-budget` (31 docs,
    4684 lines), `standards` (434 rules), `tickets.sh check` and
    `git diff --check` pass; quick gate remains pending the primary session.
