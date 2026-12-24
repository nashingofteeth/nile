kind: ticket
status: active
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

- [ ] `scripts/fixtures/benchmark.json` (schema `nile.benchmark/1`) and
      `scripts/benchmark.py` build a throwaway 2-cam show from the checked-in
      EDL/transcript/media, run scripted actions over `nile serve --stdio`,
      and score every task on invariants (`clamp_invariants`, `sync`, exact
      `duration`, read-only revision) and perception (`look.sheet` exact cells,
      labels and PPM cell colors; `listen.transcript` words/silences/
      truncation; `listen.levels` windows/summary/truncation). The JSON report
      gives per-task/dimension checks and deterministic pass/score; failed
      checks are explained and exit non-zero.
- [ ] Benchmark has checked-in fixture tasks (split, tighten/delete, fractional
      cut points) and gate coverage: pure Python parser/scoring tests plus a
      Rust end-to-end fixture test proving the all-pass report from the real
      binary, with no model or network.
- [ ] New separate workspace binary/crate `nile-mcp` connects to a running
      `nile serve` Unix socket over `nle-protocol` (never owns `serve.lock`
      or loads/writes project files), validates the server's `hello.methods`,
      and serves MCP JSON-RPC on stdio with tools `project_show`,
      `sequence_list`, `annotation_list`, `history_list`, `intent_list`,
      `intent_get`, `intent_preview` (evidence/diff/verdicts), `look_sheet`,
      `listen_transcript`, `listen_levels`, `expectation_catalog` and
      `expectation_check`.
- [ ] `nile-mcp` is read-only (`isError: true` mapped server errors; unknown
      tools/fields/invalid times refused; no approve/skip/reject/annotate/
      apply-intent, action apply, job submit, or lock ownership), with unit
      tests and real-server integration coverage of attach/lifecycle/tools/
      errors and proof the server keeps the lock and changes.
- [ ] Distribution and docs updated (`scripts/install.sh`, workspace member,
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
