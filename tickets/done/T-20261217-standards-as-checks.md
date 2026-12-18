kind: plan
status: done
area: tooling
branch:
parent:
blocked-by:

# Convert prose standards into deterministic checks

## Context

Direction requested 2026-12-17: move `nile` toward formal/deterministic
verification and standards-maintaining. The target shape is the trust pyramid
(cost rises toward the top): **codebase** > **static analysis** > **verification**
> **prose** > **human review**. A standard that can compile, fail a check, or
fail a test should not be a sentence an agent has to remember.

Prompt: "docs have become very large, introducing drift and agent context bloat
and confusion." Today `AGENTS.md` is 249 lines and `AGENTS.md` + `README.md` +
`PLAN.md` + `docs/**/*.md` total ~6,825 lines. `AGENTS.md` and the pitfalls
notes repeat model rules that tests only partially cover; an agent must read
and recall them, and no red check fires when they drift.

What already anchors the bottom of the pyramid:

- `scripts/check.sh`: fmt, clippy (both feature sets, `-D warnings`), rustdoc,
  tests, demo; plus self-tested guard scripts `line-budget.sh`,
  `complexity-budget.sh`, `docs-paths.sh`, `version-check.sh`, `tickets.sh`.
- `crates/nle-cli/tests/behaviour_*.rs` / `hostile_*.rs`; `tests/fixtures.rs`
  shared fixture; parity goldens under `scripts/parity`.
- One `Action` catalog with macro-derived `SLOTS`/`sample_actions()` and parity
  tests (`action/mod.rs`, wire catalog tests).
- Deciding/apply splits and `FakeMpv` for TUI routing.

The gap: rules still written only in prose, e.g.:

| Where | Rule | Current enforcement |
|---|---|---|
| `AGENTS.md` Layout | `nle-core` pure (no processes), `nle-protocol` no project I/O/process/socket, experts never spawn ffmpeg / read `expert.json` | convention only |
| `AGENTS.md` Layout | Low-dependency stance: runtime set frozen, no new runtime dep without explicit justification | review only |
| `AGENTS.md` Experts | Officer/client boundaries, no `nile.json`/`.nile/` writes | review only |
| `AGENTS.md` Model invariants | Every write path clamps clips; sequences clamp all; track-as-sequence ripple; gap/speed/transition rules; undo/redo restore | scattered behaviour/hostile tests, no single invariant verifier |
| `AGENTS.md` Monitor/export | `--` before positional paths, no shell; floats only at ffmpeg/IPC; export byte-identical simple path | partial/bespoke tests, no static guard |
| `AGENTS.md` Editing/TUI | One action catalog, four front-ends parity; message line one writer; hints ≤76 cols; panel sizing | some parity/render tests |
| `AGENTS.md` Playhead | Normal edits follow media frame; no-op must not move it; anchor survives while segment does; per-sequence cursor; clamp to `last_frame` | unit/behaviour tests, no invariant sweep |
| `docs/pitfalls/*` | Model rules repeated in long form (protocol, analysis, sequences, history, mpv-ffmpeg…), source of drift | docs-paths/version-check only check paths/constants |

## Plan

Direction plan, not yet sliced into per-slice tickets. Each slice gets its own
branch from `main` and ticket (or is sliced by the next agent after Slice 0),
updates `PLAN.md` when it lands, and must remain demoable/testable. Do not
rewrite the roadmap unilaterally; `AGENTS.md` changes need approval.

### Slice 0 — Inventory and doc ratchet

- Extract every imperative rule from `AGENTS.md` and `docs/pitfalls/**` into a
  **standards registry** and classify each: *enforced* (cite existing check),
  *enforce-able* (proposed guard/test), *code-shape* (refactor to type/API),
  *rationale* (keep prose, trim to why/war story).
- Proposed registry shape: one checked file (e.g. `docs/standards.toml` or a
  code-owned table) with `id`, one-line statement, `enforced_by` (test/script
  name), `doc` pointer. A small self-tested script in `check.sh` validates that
  every referenced check exists and reports rules with no enforcement, so drift
  becomes a red check and `/audit` targets the unenforced remainder instead of
  re-reading 6,800 lines. Decide whether this earns its place vs guard pointers
  only in `AGENTS.md`/tests.
- Add doc budgets (ratchet only shrinks), like `scripts/line-budget.sh` already
  does for `AGENTS.md` at 250 lines: set per-file ceilings for
  `AGENTS.md`/`docs/**` (start from current counts, lower deliberately).
- Output: per-cluster tickets for Slices 1–4, not another large document.
- Acceptance: inventory covers every bullet in `AGENTS.md`; each entry cites a
  check or has a ticket; doc-budget check fails when a doc grows.

### Slice 1 — Static analysis / boundary guards

Cheap, deterministic guards wired into `scripts/check.sh` (each with
`--self-test`/unit test, following the existing guard-script pattern):

- Crate purity: `nle-core` imports no process/IO/network/ffmpeg; `nle-protocol`
  has no project I/O, process or socket; `nle-expert-kit` boundaries.
- Experts: `experts/**` never spawns ffmpeg and nile never reads `expert.json`
  or runs experts; experts write only `experts/<name>/`.
- Runtime dependency freeze: fail when `Cargo.toml` `[dependencies]` adds an
  entry not on the allowlist (explicit justification in the change/commit).
- ffmpeg/mpv invocation hygiene: no shell (`Command::new` not `sh -c`), `--`
  before positional paths in wrapper commands; isolated mpv config/IPC socket
  constants.
- Float boundary: floats only in ffmpeg/IPC glue, not model/action logic
  (type or lint guard, not a grep if it can be a type).
- Forbidden panics / unwrap in pure core where applicable.

### Slice 2 — Verification: invariant verifier + deterministic property tests

Highest formal leverage:

- Add one executable `Document::invariants()` / project verifier that encodes
  all model invariants in one place: clips clamped to media, timeline spans,
  frame/speed/timeline math, track-as-sequence contiguity, transitions sides
  contiguous at one rate, gaps/pool, per-sequence playhead cursor, sync ripple
  invariants, reference integrity. Run it in tests and `debug_assert` on
  apply/save (and optionally a `nile verify`/serve validation path).
- Add seeded model-based tests: deterministic pseudo-random edit sequences
  (hand-rolled LCG/xorshift; keep low-dependency stance — `proptest` only if
  accepted as dev-dependency) over `Document` actions; after every op assert
  `invariants()`, and assert undo/redo round-trip restores pre-edit state;
  print seed + op log on failure so the minimal case becomes a fixed test.
- Cover: playhead anchoring/no-op, clamping, gap ripple, speed retime,
  transition trims/blends, sequence sync/overlay audio local edits, range
  delete/lift.
- Rust concept to teach: invariant checkers + decide/apply split; seeded
  generative testing; shrinking via recorded seed/log.

### Slice 3 — Codebase: types over rules

Replace prose rules with illegal states unrepresentable:

- 1-based non-zero `TrackNo`/validated track index (arguably start here or in
  Slice 1/2) so `0` cannot reach edit paths; typed `ClipId` where index/id
  confusion was a bug class; rational time newtypes/checked conversions
  (`checked_frames_to_seconds` already); speed rate type; sequence cursor type.
- CLI/TUI take percentage, model takes rate — encode at boundary type.
- Each refactor deletes the corresponding prose rule because the bad call no
  longer compiles. Name the Rust concept (newtype, typestate, exhaustive match,
  decide/apply) and its test in the commit.

### Slice 4 — Prose collapse and maintenance loop

- Shrink `AGENTS.md` to workflow + "run this / read this" pointers, each rule
  naming its guard test; target ~half current or lower after guards land.
- Trim `docs/pitfalls/*` to rationale, examples and war stories; replace
  restatable specs with invariant/test names/pointers. Keep `README.md` usage.
- Document the maintenance rule: a new standard does not land without a test
  or guard in the same commit; `/audit` queue gains a "standards coverage"
  slice.
- Run `scripts/docs-paths.sh`, `scripts/tickets.sh check`, doc budgets, full
  `scripts/check.sh`; verify changed examples.

### Explicitly out of scope for now

- TLA+/Kani-style proof work: most value is property tests + runtime invariant
  checker; proofs over a moving model are not worth the cost yet.
- Craft/UX/review conventions that cannot be code-checked stay short prose in
  `AGENTS.md`/docs, not evaluator code.

## Slice tickets (2026-12-17)

- Slice 0: `T-20261217-standards-inventory` (done) — `docs/standards.toml`,
  `scripts/standards.sh`, `scripts/doc-budget.sh`, child tickets below.
- Slice 1: `T-20261217-standards-boundary-guards` (done) plus
  `T-20261217-standards-boundary-followups` (done) — static guards and all
  43 parked rules promoted.
- Slice 2: `T-20261217-standards-invariants` (done) plus
  `T-20261217-standards-invariants-followups` (done) — invariant verifier,
  seeded tests and the remaining 298 rules promoted.
- Slice 3: `T-20261217-standards-types` (done) — validated `TrackNo`,
  `SegmentId`, `SpeedPercent` and `SequenceCursor`.
- Slice 4: `T-20261217-standards-prose-collapse` (done) — prose collapsed
  behind guards/registry with doc ceilings and the maintenance loop.
- Rationale audit: `T-20261218-standards-rationale-audit` (branch
  `feat/standards-rationale-audit`) — promote deterministically covered
  rationale rules, fix doc drift and leave manual/process rationale on its
  two open owner tickets.

Decisions chosen: inventory first; checked TOML registry; hand-rolled
deterministic property tests; staged prose collapse per area.

## Decisions for the next agent (defaults in parentheses)

1. Start with **inventory + doc ratchet** or **boundary guards**? (Inventory
   first — it defines targets and avoids prose drift; boundary guards can land
   in parallel.)
2. Standards registry file + check, or enforcement pointers only in
   `AGENTS.md`/tests? (Try the registry; drop if it becomes a second prose
   doc.)
3. Property tests: hand-rolled deterministic generator or `proptest` dev-dep?
   (Hand-rolled to preserve low-dependency stance.)
4. Docs target: aggressive one-pass or staged per area as guards land? (Staged:
   each area's slice trims its pitfall note; `AGENTS.md` collapses after its
   rules have guards.)

## Acceptance

- [x] Slice 0 inventory + classification exists, doc-budget ratchet enforced in
  `scripts/check.sh`, and child tickets cover enforced gaps.
- [x] Each guard is self-tested/covered in `check.sh` and fails on a seeded
  violation.
- [x] Invariant verifier is exercised by deterministic model-based tests with
  reproducible seeds; undo/redo round-trip covered.
- [x] Type refactors remove their prose rules; docs shrunk within budget.
- [x] A new rule without a guard is caught/reported by the maintenance check
  or audit slice.

## Outcome

Closed after all four slices and their follow-ups landed: Slice 0 inventory
`9506143b`; Slice 1 guards `5072e8a1` + follow-ups `8541e72d`; Slice 2
invariants `6c86052b` + follow-ups `fd554710`; Slice 3 types `7ab64f86`;
Slice 4 prose collapse `8fdc6193`. The rationale audit on
`feat/standards-rationale-audit` promoted the four test-covered rationale
rules (`PITFALLS.intents.004`, `PITFALLS.mpv-ffmpeg.039`,
`PITFALLS.sequences.034`, `PITFALLS.render-report.013`), moved external
duplicate-frame ownership beside the other external analysis probes, widened
`scripts/standards.sh` test refs to workspace `experts/**` tests, and fixed
the analysis sample-cache path.

Final registry: **427 rules (399 enforced, 0 enforceable, 0 code-shape, 28
rationale)**. The remaining rationale rules stay on the two open perpetual
owners `T-20261217-standards-manual-rationale` (8) and
`T-20261217-standards-rationale-maintenance` (20); the done-ticket guard
requires an open owner, so those tickets remain proposed by design.
