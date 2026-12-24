kind: plan
status: done      # proposed | active | blocked | review | done | dropped
area: intents            # docs/pitfalls/<area>.md, or tooling | docs
branch:
parent:
blocked-by:

# Verifiable edit loop: proposals, evidence, experts

## Context

Direction plan, not yet sliced. The agentic video-editing field is crowded
with live-mutating MCP tool surfaces and thin ffmpeg wrappers; the open
weakness is that agents can operate tools but cannot judge craft or verify
results (Timeline-Bench / AgenticVBench). Nile already has rare pieces:
an exact clamped timeline, one action catalog, persisted undo/provenance,
served protocol with CAS revisions, intents with expectations and
`preview_intent`, annotations/cases, CV checks, and experts as permissioned
clients.

Thesis: **nile is a local editing server where changes arrive as verifiable
proposals, experts supply the taste, and the human stays the reviewer.**
Three layers, one loop:

1. **Evidence bundle** — a proposal carries its own justification.
2. **Reviewable proposals** — a human can inspect, compare, accept or reject.
3. **Perception and experts** — agents can look/listen and supply craft;
   one flagship expert proves the loop end to end.

North-star test: on the fixture show, an expert proposes a clip edit; the
human sees the exact diff, frames and passing checks; accepts; undo restores
the pre-edit; a concurrent edit makes the stale proposal refuse with a named
conflict.

## Plan

Stages are ordered by dependency: the evidence contract serves the CLI, TUI,
expert kit, certification and any later bridge, so it comes first. Each
stage must end demoable and testable; no second roadmap.

0. **Evidence bundle.** Extend the existing `intent.preview` (not a parallel
   surface) to return: structured diff (per-track changes, clip ids, duration
   delta, playhead/anchor consequences), expectation verdicts
   (pass/fail/unknown from existing checks), bounded evidence refs
   (timestamped stills/contact sheet, audio summary, report refs), and
   provenance. Pure decide/report types in core; rendering stays behind
   ffmpeg. CLI output; tests. Rust concept: pure preview report type with
   illegal states unrepresentable; decide/apply split.
1. **Review queue.** TUI panel listing proposed intents with diff, stills
   and verdicts; accept applies in one undo step; reject/annotate; stale-base
   proposals refuse naming the conflict; two proposals on one base can be
   viewed as alternates. Exit: review without opening `nile.json`.
2. **Perception and expectation catalog.** Bounded agent-facing look/listen
   methods: contact sheets at chosen times/cuts with timecodes, transcript/
   silence/loudness slices. A small named expectation catalog mapping to
   existing checks (clamp invariants, sync, duration, CV checks, audio levels).
   Bound frames/time windows/sizes. Exit: an expert can answer whether a cut
   matches the brief from evidence alone; expectations deterministic and tested.
3. **Flagship expert and certification.** One polished expert (clip is
   furthest along) runs inspect -> propose with expectations -> review
   evidence -> apply -> record. Fixture acceptance run as a certification
   report; harness lives in the kit/scripts, not nile (nile never reads
   `expert.json` or runs experts). Exit: a fixture project reproduces a
   passing certified run with evidence; failures are explained.
4. **Show it.** Thin public benchmark from the 2-cam show fixture (tasks
   scored on invariants + perception); only then a separate thin MCP client
   over the protocol for distribution, exposing the same review model.

Guardrails: nile stays model-free and tool-only; experts never render;
one contract, no side paths; no marketplace, GUI, generation, cloud or
tool-count parity; bounded reads are also a security boundary.

## Open decisions

- Flagship expert for Stage 3: clip or multi-cam/podcast cut.
- Exact expectation kinds and evidence budgets/sizes.
- How alternates are represented (sequences, branches, or proposal groups).
- Whether the evidence/diff shape bumps protocol (compat: none, by design).
- Benchmark scope: fixture tasks and scoring without shipping a model.

## Acceptance

- [x] Plan refined into per-stage tickets; Stage 0 (`intent.preview` diff,
      expectation verdicts, bounded evidence refs) is the first slice.
- [x] Stage 0 CLI shows diff, checks and frames without applying; stale
      proposals fail cleanly.
- [x] North-star loop passes on the fixture show and is covered by tests.

## Outcome

Stage 0 (`T-20261223-verifiable-evidence-bundle`), Stage 1
(`T-20261223-verifiable-review-queue`), Stage 2
(`T-20261223-verifiable-perception-catalog`), Stage 3
(`T-20261223-verifiable-flagship-certification`) and Stage 4
(`T-20261223-verifiable-benchmark-mcp`) all landed. The loop now has pure
evidence previews, the TUI review queue, bounded look/listen and named
expectation checks, clip inspection/certification with a passing fixture
report, a public invariants+perception benchmark (`scripts/benchmark.py`) and
the separate read-only `nile-mcp` protocol bridge. North-star fixture tests
cover the stale-refusal/accept/undo loop and certification; no separate MCP
client/model lifecycle entered nile.
