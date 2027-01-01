kind: ticket
status: proposed
area: protocol
branch:
parent:
blocked-by:

# Multi-target export from one submission

## Context
`export_preset` is a per-sequence setting and a render job renders one chosen
target; `sequence derive`/`fit`/`audio-source` can produce reframed variants,
and durable jobs already group submissions with a `BatchId`, snapshot the
project, publish atomically and stream events. Delivery usually needs several
outputs from one cut (e.g. 16:9 master, 9:16 refit, audio-only or clean
audio). Today that means repeated manual derives and submits.

## Acceptance
- [ ] A job submission can list multiple targets (each: output path, preset,
      fit/canvas and optional audio-source/range), validated as a set
      (duplicate output paths refused, unsupported combinations typed), and
      queued on one snapshot with a shared batch id.
- [ ] Each target renders from its own derived snapshot (never mutating the
      stored project/active sequence), publishes atomically with the existing
      temp/publish rules, and progress/terminal events name the target; one
      failed target does not hide others, and `job ls/wait/cancel/prune
      --batch` report per-target state deterministically.
- [ ] CLI (`nile job submit`/`export --target …` if chosen) and protocol calls
      share one validation path; stale CAS, `serve.lock`, no-overwrite and
      hidden-temp cleanup semantics are unchanged and tested.
- [ ] Tests: job store validation/derive tests, dispatcher partial-failure
      and cancel-between-targets tests, `serve_jobs`/`job_batch_cli` style
      batteries, and wire-call schema tests; docs `docs/pitfalls/protocol.md`
      updated; MCP remains read-only.

## Plan
- Keep targets as data on a job submission; derive each target through the
  existing `sequence derive` model path so frame/canvas validation stays in
  one place. Do not introduce a second export engine.
- Decide whether one job record fans out child renders or one job carries a
  per-target status list; choose whichever preserves terminal-only cleanup
  and crash recovery simpler.
- Rust concept to teach: a validated target-set type (constructor refuses bad
  sets) and ownership of snapshots per target.

## Outcome
