kind: ticket
status: active
area: tooling
branch: feat/standards-boundary-guards
parent: T-20261217-standards-as-checks
blocked-by:

# Standards Slice 1: static boundary and hygiene guards

## Context

Slice 0 (`T-20261217-standards-inventory`) inventoried prose standards into
`docs/standards.toml` and classified crate purity, dependency freeze,
expert/client boundaries, ffmpeg/mpv invocation hygiene and float/panic
boundaries as enforceable guards. Add cheap deterministic checks wired into
`scripts/check.sh` and both CI jobs, following the self-tested guard-script
pattern.

## Acceptance

- [ ] Crate purity guard: `nle-core` imports no process/IO/network/ffmpeg
  crates; `nle-protocol` has no project I/O, process or socket; `nle-expert-kit`
  boundary rules are checked; self-test proves seeded violations fail.
- [ ] Experts boundary guard: `experts/**` never spawns ffmpeg or reads/writes
  nile-owned `nile.json`/`.nile/` directly; nile never reads `expert.json` or
  runs experts; self-test proves a seeded violation fails.
- [ ] Runtime dependency allowlist guard fails when `Cargo.toml`
  `[dependencies]` gains an entry outside the frozen allowlist (with an
  explicit justification path documented); self-test covers it.
- [ ] ffmpeg/mpv invocation guard checks no shell (`sh -c`/`bash -c`) and `--`
  before positional paths in wrappers, plus isolated mpv config/IPC constants;
  self-test covers seeded violations.
- [ ] Float-boundary or forbidden-panic guard (type/lint/grep as appropriate)
  is wired with a self-test, or the inventory entry is reclassified with a
  reason if not enforceable cheaply.
- [ ] Registry entries moved from `enforceable` to `enforced` cite the new
  script; full gate passes and docs name the guards.

## Plan

- Add one self-tested guard per rule family (or a single `scripts/standards-boundaries.sh`
  with subchecks and seeded self-tests), add to `scripts/check.sh`, CI check
  and docs workflows, and shellcheck targets.
- Keep the runtime set frozen: guards use bash/awk/rust existing tools only;
  no new cargo dependency.
- Update `docs/standards.toml` enforced_by citations and trim the matching
  prose only where a guard makes the sentence redundant.

## Outcome
