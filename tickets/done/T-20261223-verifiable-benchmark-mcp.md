kind: ticket
status: done
area: intents
branch: feat/verifiable-benchmark-mcp
parent: T-20261217-verifiable-edit-loop
blocked-by:

# Verifiable edit loop Stage 4: public benchmark and protocol-backed MCP bridge

## Context

Stages 0–3 landed evidence previews, the TUI review queue, bounded
perception/expectation reads and the clip expert's certification loop. The
remaining Stage 4 direction is to show the loop publicly: a thin benchmark on
the checked-in 2-cam show fixture scored on invariants + perception, and a
separate thin MCP client over the live protocol for distribution that exposes
the same review model without putting expert/lifecycle logic in nile.

## Acceptance

- [x] `scripts/fixtures/benchmark.json` (schema `nile.benchmark/1`) and
      `scripts/benchmark.py` build a throwaway 2-cam show from the checked-in
      EDL/transcript/media, run scripted actions over `nile serve --stdio`,
      and score every task on invariants (`clamp_invariants`, `sync`, exact
      `duration`, read-only revision) and perception (`look.sheet` exact cells,
      labels and PPM cell colors; `listen.transcript` words/silences/
      truncation; `listen.levels` windows/summary/truncation). The JSON report
      gives per-task/dimension checks and deterministic pass/score; failed
      checks are explained and exit non-zero.
- [x] Benchmark has checked-in fixture tasks (split, tighten/delete, fractional
      cut points) and gate coverage: pure Python parser/scoring tests plus a
      Rust end-to-end fixture test proving the all-pass report from the real
      binary, with no model or network.
- [x] New separate workspace binary/crate `nile-mcp` connects to a running
      `nile serve` Unix socket over `nle-protocol` (never owns `serve.lock`
      or loads/writes project files), validates the server's `hello.methods`,
      and serves MCP JSON-RPC on stdio with tools `project_show`,
      `sequence_list`, `annotation_list`, `history_list`, `intent_list`,
      `intent_get`, `intent_preview` (evidence/diff/verdicts), `look_sheet`,
      `listen_transcript`, `listen_levels`, `expectation_catalog` and
      `expectation_check`.
- [x] `nile-mcp` is read-only (`isError: true` mapped server errors; unknown
      tools/fields/invalid times refused; no approve/skip/reject/annotate/
      apply-intent, action apply, job submit, or lock ownership), with unit
      tests and real-server integration coverage of attach/lifecycle/tools/
      errors and proof the server keeps the lock and changes.
- [x] Distribution and docs updated (`scripts/install.sh`, workspace member,
      boundaries allowlist, `docs/cli.md`, `docs/pitfalls/protocol.md`,
      `README.md`, `PLAN.md`, standards wording), docs stay within ceilings;
      full gate, review, fixes, close, merge, main gate, push and CI track.

## Plan

1. Benchmark slice: write checked-in task fixture + Python protocol runner and
   scoring functions; add Python unit/contract tests and Rust fixture
   integration; docs.
2. MCP bridge slice: add `crates/nile-mcp` with shared MCP loop/tool catalog,
   protocol client over Unix socket, read-only review/perception tools, CLI
   argument handling and tests; update boundary script, install script and
   standards/docs.
3. Run focused tests, full branch gate, `nile-review`, fix findings, close
   ticket, merge `--no-ff`, full main gate, push, clean worktrees/branches,
   append review ledger and track CI.

## Outcome

Stage 4 landed the public verifiable-edit benchmark and the separate
protocol-backed MCP review bridge:

- Benchmark: `scripts/fixtures/benchmark.json` (`nile.benchmark/1`) defines
  split, clip-delete and fractional-cut tasks over the checked-in 2-cam show.
  `scripts/benchmark.py` builds a throwaway fixture project (EDL, transcript,
  audio product), applies actions via `nile serve --stdio`, and scores
  invariants (`clamp_invariants`, `sync`, exact duration, read-only revision)
  plus perception (`look.sheet` exact cells/labels/PPM pixels including
  non-default 240x120 cells, `listen.transcript` words/silences/truncation,
  `listen.levels` windows/summary/truncation). It prints a deterministic JSON
  report with per-task/dimension checks and explanations, exits nonzero on
  failed checks, and refuses existing `--keep` directories.
- `nile-mcp`: new workspace binary/crate that is a client of a live
  `nile serve` Unix socket over `nle-protocol` (read timeout, never owns
  `serve.lock` or opens/writes project files), validates `hello.methods`, and
  serves read-only MCP tools: project/sequence/annotation/history reads,
  intent list/get/preview evidence bundles, `look_sheet`, `listen_transcript`,
  `listen_levels`, `expectation_catalog`/`expectation_check`. Server refusals
  map to `isError` tool errors; transport failures write the explained error
  then drop the connection so a desynced socket is never reused. No
  mutation/approval/apply-intent/action-apply/job tools exist. Distribution:
  workspace member, `scripts/install.sh` installs it, boundaries guard its
  timeout and forbid expert dependencies.

Commits: `932d6953` benchmark + tests; `b8a2d9a3` nile-mcp crate + tests +
install/boundaries; `76ee7767` docs/standards/ticket; `c915d5ae` F01.1–F06.1
fixes (timeouts, event drain, safe --keep, cell-dimension guard, expert
boundary, perception integration); `719849e2` F07.1 fatal connection drop;
`66d1a912` F08.1 doc/stderr cleanup.

Gate: branch `4689 passed, 0 failed, 0 ignored` (3748 default + 941 headless);
all budgets/standards/docs/clippy/rustdoc/release/demo green; local shellcheck
skipped (CI runs it). Review clean after `719849e2`; F08.1 comment/stderr nit
fixed in `66d1a912` with focused tests and full gate re-run. Deferred: none
for this slice.
