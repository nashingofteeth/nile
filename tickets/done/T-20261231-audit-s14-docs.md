kind: ticket
status: done
area: tooling
branch: fix/audit-s14-docs

# Audit S14: TUI key docs and grammar guards

## Context

The fresh 2026-12-31 audit found clap's `split` help claiming the TUI key is
`s` (the sequence switcher; `c` splits) and no guard tying README TUI key
tables/claims to the key handlers.

## Acceptance
- [x] `split` help names TUI `c` and a guard refuses the stale `s` claim.
- [x] README TUI key tables and key claims are guarded against key dispatch
      and live handler behavior.
- [x] Focused tests, clippy, fmt, budgets, standards, tickets and diff pass;
      quick gate 5,147 passed recorded.

## Plan

Fix clap help; add a README key-table/source scan and live key-dispatch
claims in the TUI tests, plus a docs_grammar guard for `split` help.

## Outcome

Commit range: `b39fcc8e`..HEAD (review-fix commit updates the key guard to
scope Normal-mode dispatch, handle `:transcript` as a command row, and scan
colon rows against `COMMAND_HELP`).
- `crates/nle-cli/src/cli/mod.rs`: `split` help now names TUI `c`; guarded by
  `docs_grammar::split_help_names_the_tui_cut_key`.
- `crates/nle-cli/src/tui/tests/docs_keys.rs` (new, wired in
  `tui/tests/mod.rs`): `readme_tui_key_tables_match_key_dispatch` checks every
  README TUI table key against `keys/mod.rs` arms, and
  `readme_tui_key_claims_match_live_handlers` drives the handlers to pin cut,
  sequence switcher, speed prompt, reload, pool/view/settings/fx/extend modes,
  undo/redo and insert gap.
- Focused `docs_keys` 2 passed, `docs_grammar` 9 passed; clippy, rustdoc, fmt,
  line/complexity/doc budgets, standards, tickets check and diff check pass.
- Updated `scripts/parity/cli-help*.txt` snapshots for both the full and
  headless help trees; `tests/help.rs` passes on both feature sets.
- Quick gate (`scripts/check.sh --quick`): pre-review 5,147 passed, 0 failed,
  0 ignored; post-review-fix rerun also 5,147 passed, 0 failed, 0 ignored.

Residual risk: the guard covers README key tables and selected live mode/action
claims; prose key claims outside the tables (effects panel, visual/extend
paragraphs) remain reviewed by hand.
