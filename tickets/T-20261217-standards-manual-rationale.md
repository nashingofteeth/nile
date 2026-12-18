kind: ticket
status: proposed
area: tooling
branch:
parent: T-20261217-standards-as-checks
blocked-by:

# Standards manual-outcome rationale rules

## Context

After the invariant follow-up triage and the rationale audit, these eight
rules describe manual checks or external owners and stay `rationale` prose
rather than pretending a test covers them (`PITFALLS.analysis.041` moved
here from the maintenance owner; `PITFALLS.render-report.013` was promoted
to `enforced`):

- `PITFALLS.analysis.041`–`043` — duplicate frames, pumping and
  rendered-vs-source are owned externally by `clipgen audit --rendered`;
  nile's in-tree `CropStable` check
  (`crates/nle-core/src/expect/tests/crop.rs`) is not a duplicate/pumping
  detector (owning check: `docs/pitfalls/analysis.md`
  `#media-probes-verifyaudit` and the external `clipgen audit --rendered`).
- `PITFALLS.otio.014`–`017` — manual DaVinci Resolve 18.5+ smoke checklist
  actions (project setup, Import Timeline, confirmation, relink/record);
  shape/path coverage is automated in `crates/nle-core/src/otio_export/tests.rs`
  and `crates/nle-cli/tests/behaviour_export_otio.rs`, but Resolve UI/version
  confirmation is not run in CI (owning check: `docs/pitfalls/otio.md`
  manual checklist with the recorded 2026-12-17 smoke run).
- `PITFALLS.render-report.010` — process guidance on split-agent count
  (owning check: `docs/worktrees.md`).

## Acceptance

- [ ] When a manual check gains an automated owner (or the external owner
  changes), update/reclassify its registry entry and the owning doc together.
- [ ] Keep `scripts/standards.sh --report` free of unowned or done-ticket
  gaps; rationale statements stay one line <=180 chars and point at existing
  docs.

## Plan

- Review this ticket during `/audit` S14 docs drift or whenever the Resolve
  smoke checklist, external clipgen audit ownership or split-agent guidance
  changes.

## Outcome
