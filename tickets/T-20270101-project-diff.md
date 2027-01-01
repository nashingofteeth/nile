kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Read-only project diff

## Context
Projects are validated JSON with a pure model and stable ids, but there is no
way to answer "what changed between these two saves/branches" outside git's
text diff of a large JSON file. Reviews, expert outcomes and debugging would
benefit from a semantic, read-only diff. It must never migrate or write.

## Acceptance
- [ ] `nile diff A.json B.json` (and `-` for stdin or a sequence filter) loads
      both projects read-only through the normal version-first validation and
      prints grouped deltas: media pool, sequences, track layout, clips
      (added/removed/trimmed/moved/retimed/effects changed), transitions,
      annotations/markers, sequence settings and audio settings, with ids and
      exact rational times/frames.
- [ ] Exit codes are deterministic: 0 identical, 1 different, 2 load/refusal
      error; `--json` emits a stable documented shape (versioned) for tooling,
      and loading a different project/history version is a clear refusal, not
      a migration attempt.
- [ ] No files are created or modified (including `nile.json`, sidecars,
      caches, or `.nile/`); a read-only fixture directory proves it.
- [ ] Tests: pure diff engine unit tests (each delta class, id vs index
      distinction, reordered vs changed), CLI behaviour tests for exit codes
      and JSON schema fixture, load-refusal tests for old versions and
      invariant-failing files.
- [ ] `docs/cli.md` entry and README mention added; `scripts/check.sh` green.

## Plan
- Implement the comparison in `nle-core` as a pure function over two
  `Project` values; `nle-cli` only loads and formats. Share a small
  renderer abstraction so text and JSON derive from one delta struct.
- Normalize unordered collections by stable ids before comparing so
  serialization order does not produce noise; treat known defaults
  explicitly.
- Rust concept to teach: `enum` delta variants with exhaustive matching and
  pure functions over borrowed models (no cloning project state to compare).

## Outcome
