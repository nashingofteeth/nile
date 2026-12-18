kind: ticket
status: done
area: tooling
branch: feat/standards-invariants-followups
parent: T-20261217-standards-as-checks
blocked-by:

# Standards invariant follow-ups

## Context

Slice 2 (`T-20261217-standards-invariants`) landed the executable invariant
verifier, seeded property tests and nine promoted rules. The remaining
enforceable rules inventoried for this slice still need deliberate guards or
tests; keep them on an open ticket so `scripts/standards.sh --report` does not
attribute open work to a done branch.

## Acceptance

- [x] Triage the remaining enforceable invariant rules; add a deterministic
  invariant/test where cheap, otherwise reclassify with a reason and cite the
  owning check.
- [x] Keep the registry free of open rules parked on done tickets.
- [x] Full gate passes and any new guard has a seeded self-test.

## Plan

- Start from `./scripts/standards.sh --report` for this ticket; cluster by
  area and fold small checks into the verifier or existing behaviour tests.

## Outcome

Triaged all 306 remaining enforceable rules: 298 promoted to `enforced`
citing existing focused tests plus the new coverage below; 8 manual/external-
owner rules reclassified as `rationale` on open
`T-20261217-standards-manual-rationale` with their reasons and owning checks
(analysis pumping/rendered-vs-source, OTIO Resolve smoke steps, render-report
split-agent guidance and poll-vs-lock note). Registry totals: **427 rules
(395 enforced, 0 enforceable, 0 code-shape, 32 rationale)**.

`scripts/standards-boundaries.sh` gained self-tested guards for sampling/
timeline purity, the normal-exit Rex pane close, launcher `--no-stream`
wiring and `local_path_arg_os` on OsString argv sites.

Rust coverage added/extended: sampling symlink spellings, malformed/orphan
cache rewrites, symlink-safe prune and non-UTF-8 audio argv; analyzer
geometry/rate/channel/count cross-checks, product limits and sidecar response
contracts; protocol catalog effect/length/transition/annotation-grid wire
forms and server over-cap line refusal; subject/audio/product validation
branches, product store foreign/corrupt handling and adoption symlink refusal;
proxy/span key version/path/mtime/track coverage,
stream slice canvas/playhead, audio-master settings/split hashing, loudnorm
literal target, extreme speedup atempo, no `-threads`, and report-write
failure survival; crop crop-key validation; EDL earliest-event origin;
detect-edits extra-stream warning and project-grid append snap; annotation
active-track/note-not-rendered/save-validation/crop_stable alias and
transcript/product separation; ATEM session files/map precedence/group parts/
append canvas-tracks-history; intent store ids/caps/provenance/panel
non-mutation; and document history reset.

Review fixes F17.1–F17.5 folded in: sheet/black OsString ffmpeg args now use
`local_path_arg_os` with a sheet argv test and a call-site guard (plus seeded
lossy-call tests), Outcome counts/citations corrected, and
`docs/pitfalls/analysis.md` points at the current open tickets.

Verification: `scripts/standards-boundaries.sh --self-test` and live check,
`scripts/standards.sh --self-test` and live check, `scripts/doc-budget.sh`,
`scripts/line-budget.sh`, `scripts/docs-paths.sh`, `scripts/version-check.sh`,
`scripts/tickets.sh check`, 29 Python contract tests, and full
`scripts/check.sh`: **4184 passed, 0 failed, 0 ignored** (3352 default + 832
headless; demo passed; project v30/history v33).
