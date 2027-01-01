kind: ticket
status: active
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
- [ ] `PITFALLS.playhead.008` cites the real pool toggle and session action
      classification tests; `docs/pitfalls/playhead.md` guard list names them;
      maintenance contract test pins citations and doc guard list.
- [ ] `docs/pitfalls/playhead.md` qualifies TUI armed extend edge landing
      versus serve/one-shot Extend shared media/source-frame anchoring and
      undo's caller `from`; `PITFALLS.playhead.003` statement/tests and stale
      `PLAN.md` wording align; maintenance contract test pins the wording.
- [ ] Focused pool/playhead/session/CLI/serve tests, maintenance contract
      tests, clippy, fmt, line/complexity/doc/standards/docs-paths/tickets and
      diff checks pass; quick gate left to primary. `AGENTS.md` residual noted.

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
