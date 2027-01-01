kind: ticket
status: done
area: tooling
branch: fix/audit-s12-playhead
parent:
blocked-by:

# Fix S12 playhead audit findings

## Context
The 2026-12-31 S12 audit of playhead anchoring found two drift issues:
- F12.1: `docs/standards.toml` `PITFALLS.playhead.008` cites no test for the
  pool clause and omits `crates/nle-cli/src/tui/tests/pool.rs`
  (`toggling_the_pool_leaves_the_timeline_playhead_put`) and
  `crates/nle-cli/src/session/playhead.rs`
  (`non_media_actions_do_not_reanchor`); `docs/pitfalls/playhead.md`'s guard
  list also omits the pool test file.
- F12.2: `docs/pitfalls/playhead.md:5` says "extend commits land on the edge"
  unqualified; only TUI armed extend commits do. Serve and one-shot CLI sole
  `Extend` actions land by the shared media anchor (source frame), matching
  `PITFALLS.playhead.003`'s TUI-only edge restriction. `PLAN.md` repeats the
  unqualified claim. `AGENTS.md:119` still carries the unqualified wording and
  needs user approval to change.

## Acceptance
- [x] `PITFALLS.playhead.008` cites the real pool toggle and session action
      classification tests; `docs/pitfalls/playhead.md` guard list names them;
      maintenance contract test pins citations and doc guard list.
- [x] `docs/pitfalls/playhead.md` qualifies TUI armed extend edge landing
      versus serve/one-shot Extend shared media/source-frame anchoring and
      undo's caller `from`; `PITFALLS.playhead.003` statement/tests and stale
      `PLAN.md` wording align; maintenance contract test pins the wording.
- [x] Focused pool/playhead/session/CLI/serve tests, maintenance contract
      tests, clippy, fmt, line/complexity/doc/standards/docs-paths/tickets and
      diff checks pass; quick gate 5,146 passed. `AGENTS.md` residual noted.

## Plan
- Cite the existing pool and session classification guards in
  `PITFALLS.playhead.008` (and the serve/CLI extend media anchor guards in
  `PITFALLS.playhead.003`), add the missing files to the playhead doc guard
  list, and add a maintenance contract test for the citations and guard list.
- Qualify extend playhead wording in `docs/pitfalls/playhead.md`, the
  `PITFALLS.playhead.003` statement, and the stale `PLAN.md` bullet; add a
  one-shot CLI extend test proving it follows the shared media frame, and pin
  the wording with a maintenance contract test. Record the `AGENTS.md:119`
  residual in this ticket without editing `AGENTS.md`.
- Rust concept: the classify/reanchor split keeps the shared landing policy
  behind one pure `land`/`land_batch` function, while front-ends only choose
  the track and extend-mode undo attribution; contract tests keep the prose
  pointing at the real guards.

## Outcome
- Branch `fix/audit-s12-playhead`, base `95e1d098`; commit `3950c38b` (citations,
  wording, contract tests and CLI extend guard), plus this ticket close. The
  ticket was not present on the branch base, so it was filed active in the
  first commit and closed here.
- F12.1: `PITFALLS.playhead.008` now cites
  `test:crates/nle-cli/src/tui/tests/pool.rs::toggling_the_pool_leaves_the_timeline_playhead_put`
  and
  `test:crates/nle-cli/src/session/playhead.rs::non_media_actions_do_not_reanchor`;
  `docs/pitfalls/playhead.md` guard list names `tui/tests/pool.rs`,
  `session/playhead.rs` and `serve/tests/actions.rs`; contract test
  `test_playhead_008_cites_pool_and_classification_guards` pins the citations
  and guard list.
- F12.2: `docs/pitfalls/playhead.md` now states TUI armed extend commits land
  on the edge, serve/one-shot Extend follows the shared media anchor (source
  frame), and undo returns to the caller's `from`;
  `PITFALLS.playhead.003` states the serve/CLI shared media frame and cites
  `serve_applies_media_anchor_to_a_sole_extend` plus the new CLI guard
  `cli_extend_follows_the_media_frame_not_the_committed_edge`; the stale
  unqualified `PLAN.md` bullet is qualified; contract test
  `test_playhead_doc_scopes_extend_edge_landing_to_tui` pins the doc, rule,
  citations and PLAN wording. `docs/history.md` and other docs were scanned and
  had no stale unqualified playhead-extend claim.
- Residual for user/primary approval (not edited): `AGENTS.md:119` still says
  "extend lands on the edge" unqualified; `docs/standards.toml` `AGENTS.44`
  mirrors that line and was also left unchanged pending approval. Align both
  with `PITFALLS.playhead.003` in the approved slice; tracked by open follow-up
  `T-20261231-agents-playhead-extend-wording` and a `PLAN.md` Open/deferred
  bullet.
- Verification observed: `cargo test --locked -p nile --bin nile --` focused
  pool/playhead/session/serve filters 40 passed; integration
  `behaviour_history` 15 passed and `behaviour_playhead_cli` 2 passed;
  `python3 -m unittest scripts/tests/test_standards_maintenance_contract.py`
  48 passed. Default and headless `cargo clippy --locked --all-targets --
  -D warnings`, rustdoc, `cargo fmt --all --check`, `line-budget`,
  `complexity-budget`, `doc-budget` (31 docs, 4,683 lines), `standards` (434
  rules: 408 enforced, 0 enforceable, 0 code-shape, 26 rationale),
  `standards-boundaries`, `docs-paths`, `tickets.sh check` and
  `git diff --check` pass.
- Quick gate (`scripts/check.sh --quick`): 5,146 passed, 0 failed, 0 ignored.
- Review follow-up `0bc1f055`: filed proposed ticket
  `tickets/T-20261231-agents-playhead-extend-wording.md` and PLAN deferral for
  the AGENTS.md:119 / AGENTS.44 wording approval slice.
