kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Second benchmark fixture: talking-head with b-roll and music

## Context
`scripts/benchmark.py` scores the public 2-cam fixture on invariants and
perception (`README.md`, `docs/clipgen-port.md`). One fixture only exercises
multicam/sync; audio mixing, reframing, captions and title/annotation flows are
not benchmarked. A deterministic second fixture would broaden the regressions
the verifiable loop covers without adding another demo project.

## Acceptance
- [ ] A second generated fixture (talking-head + b-roll cutaways + music bed
      + optional captions text source) is produced deterministically by the
      existing fixture generator with a bumped `FIXTURE_REV` (or an isolated
      fixture id) and documented expected checksums/durations.
- [ ] `scripts/benchmark.py` can select fixtures (`--fixture talking-head` or
      equivalent, default preserving today's 2-cam output), runs the same
      invariant + perception scoring, and prints per-fixture and aggregate
      results in a stable format (JSON option documented).
- [ ] The fixture exercises at least: linked A/V import, a reframed derived
      sequence (`fit`/`cover`), an audio gain/normalize path, an annotation/
      marker range, and a still export; expectations use the documented
      unverifiable-vs-verdict rules.
- [ ] CI/scripts docs (`docs/clipgen-port.md`, `README.md` benchmark line) and
      fixture cache notes updated; `scripts/check.sh` and the python contract
      tests green; no absolute paths or network access in the fixture.

## Plan
- Prefer procedural generation with minimal synthetic media (color bars/
      sine tones + a tiny spoken/word-timed stub if needed) so the fixture is
      small and reproducible; avoid committing large binaries.
- Keep the benchmark harness generic: fixture manifests describe inputs and
      expected checks, the scorer stays unchanged.
- Rust concept to teach (if a Rust helper is touched): deterministic fixtures
      as data with content-addressed cache keys.

## Outcome
