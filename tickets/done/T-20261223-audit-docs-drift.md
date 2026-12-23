kind: ticket
status: done
area: docs
branch: fix/audit-docs-drift
parent:
blocked-by:

# Audit fixes: README, roadmap, history and pitfall doc drift

## Context

Audit pin `d74939b9` S14 plus adjacent S01/S02/S04 drift findings:

- S14 F14.1: README expert bullet still claims a pre-apply human gate while
  experts apply derived sequences post-review (or `--propose-only`).
- S14 F14.2 / S02 F01.8: README state says grouped "by stem"; `state_dir`
  keys on `project-` + the project file name.
- S14 F14.3: PLAN "Next up" names already-landed tickets and line 11 puts
  full-fade owner identity on an old feature branch though it landed (v32/v35);
  residual track_shift/full-fade cleanups are done, linked A/V pairs open.
- S14 F14.4: PLAN says parallel 2–4 proxy worker windows are the fallback;
  preview renders windows sequentially on the one preview worker.
- S14 F14.5: closed reduction-plan paragraph claims the final tree measures
  56,964/68,363; the pin measures 70,177/95,943 in crates (95,975/123,120
  with experts), and the numbers are historical at T6 close.
- S14 F14.6: mpv pitfall says proxy windows render in bounded workers.
- S14 F14.7: analysis/EDL/OTIO/mpv pitfalls cite `hostile_edit.rs` for tests
  that live in `hostile_io.rs`.
- S14 F14.8 / S01 F06.1: sequences pitfall's front-end lists omit CLI
  fit/rename/rm and TUI audio, and claim `Document::select_sequence` saves.
- S04 F03.5: history doc omits ATEM import and migrate reset from re-baseline
  sites.

## Acceptance

- [x] README expert flow and project-file-name state wording are current.
- [x] PLAN next-up, full-fade/track-shift status, historical measurement and
      sequential preview fallback are accurate.
- [x] mpv/analysis/EDL/OTIO pitfalls cite `hostile_io.rs` and describe
      sequential preview builds.
- [x] sequences pitfall states explicit caller saves and lists actual
      TUI/CLI commands.
- [x] history doc includes ATEM import and `project migrate` reset.
- [x] Budgets, paths/links, standards and tickets checks pass; review clean
      (markdown-only fast path).

## Plan

- Update README, PLAN and docs/history.md for roadmap/user-facing drift.
- Update affected pitfall docs, run doc-budget/docs-paths/standards, commit,
  rebase, review and close.

## Outcome

Completed on `fix/audit-docs-drift`, commits `f8728932`, `1bf694a6`, `c3b0e14c`:
- README now describes the post-review expert flow and keys state by project
  file name; PLAN reflects landed/next-up status, historical T6 measurements
  with a current-measure pointer, sequential preview fallback, and track-shift
  / full-fade status; history includes ATEM import and pre-v36 migrate resets.
- Pitfall notes point analysis/EDL/OTIO/stream guards at their real tests,
  describe sequential preview windows, state that `select_sequence` callers
  persist explicitly (`persist_with_ui` in the TUI), and list the actual
  TUI/CLI sequence commands.
- Markdown-only checks: `scripts/check.sh --docs` (including doc budget,
  docs paths, standards, docs grammar and course skill docs), `tickets.sh
  check` and `git diff --check` green; review clean after F01.k–F03.k fixes.

Deferred: none (S14 F14.1–F14.8 plus S01 F06.1, S02 F01.8, S04 F03.5 resolved).
