kind: todo
status: proposed
area: docs
branch:
parent:
blocked-by:

# Decide on-disk schema stability policy before 0.4 / broader adoption

## Context
`nile` is currently at product version `0.3.0` with `PROJECT_VERSION = 37` and
`HISTORY_VERSION = 40`. The deliberate "no silent compatibility" policy (rejecting
old versions and requiring explicit `nile project migrate` for v25–v36) kept the
model clean during rapid M0–M6 iteration, but 37 schema bumps in `0.x` creates real
upgrade friction if external users start keeping long-lived projects.

Before landing major new backlog features (`T-20261210-nested-sequences`,
`T-20261214-gui`) or cutting `0.4.0`+, we should settle the schema evolution
policy.

## Acceptance
- [ ] Written decision recorded in `PLAN.md` / `docs/pitfalls/sequences.md` (and
      `AGENTS.md` if rules change, with approval) covering:
      1. Whether additive optional fields with defaults may land without bumping
         `PROJECT_VERSION`, or whether strict per-feature bumps continue through
         `0.x`.
      2. How long `nile project migrate` retains support for older schema versions
         (current window: v25–v36 → v37) and how migration retirement is tested.
      3. Whether `HISTORY_VERSION` remains ephemeral/resettable on migrate or
         needs forward compatibility.

## Plan
- Review recent schema bumps (v28–v37) to see which were purely additive vs
  genuinely breaking.
- Weigh strict-version safety (no silent misread by older binaries) against
  user-facing migration churn (e.g. a `min_reader_version` / feature-flag field
  or batched schema bumps per minor release).

## Outcome
