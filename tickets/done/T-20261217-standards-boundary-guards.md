kind: ticket
status: done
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

- [x] Crate purity guard: `nle-core` imports no process/network/ffmpeg
  (its project/state/sidecar file I/O is allowed); `nle-protocol` has no
  project I/O, process or socket; `nle-expert-kit` boundary rules are checked;
  self-test proves seeded violations fail.
- [x] Experts boundary guard: `experts/**` never spawns ffmpeg or reads/writes
  nile-owned `nile.json`/`.nile/` directly (including multi-line tainted and
  `File::open` paths); nile never reads `expert.json` (path-qualified too) or
  runs experts (binary names derived from `experts/*/Cargo.toml`); self-test
  proves seeded violations fail and an `ffmpeg is not installed` message passes.
- [x] Runtime dependency allowlist guard fails when any `Cargo.toml`
  `[dependencies]`, `[dev-dependencies]`, `[build-dependencies]` or
  `[target.'cfg(...)'.dependencies]` table gains an entry outside the frozen
  allowlist (record any justified addition in the script and commit); self-test
  covers it and workspace-level allowed deps.
- [x] ffmpeg/mpv invocation guard checks no shell (`sh -c`/`bash -c`) and `--`
  plus `local_path_arg`/`input_args` at every production ffmpeg/ffprobe spawn
  site (known sites listed as a fail-closed allowlist, sampling flags asserted),
  plus isolated mpv config/IPC constants; self-test covers seeded violations.
- [x] Float-boundary or forbidden-panic guard (type/lint/grep as appropriate)
  is wired with a self-test, or the inventory entry is reclassified with a
  reason if not enforceable cheaply.
- [x] Registry entries moved from `enforceable` to `enforced` cite the new
  script; full gate passes and docs name the guards (`docs/worktrees.md`).

## Plan

- Add one self-tested guard per rule family (or a single `scripts/standards-boundaries.sh`
  with subchecks and seeded self-tests), add to `scripts/check.sh`, CI check
  and docs workflows, and shellcheck targets.
- Keep the runtime set frozen: guards use bash and python3 >= 3.11
  (stdlib `tomllib`, as `scripts/standards.sh` does); no new cargo dependency.
- Update `docs/standards.toml` enforced_by citations and trim the matching
  prose only where a guard makes the sentence redundant.

## Outcome

Implemented `scripts/standards-boundaries.sh` (self-tested, wired into
`scripts/check.sh`, `.github/workflows/check.yml`, `docs.yml` and
`scripts/shellcheck-targets`; prose in `docs/worktrees.md`). It enforces crate
purity, expert/client boundaries (taint-aware direct-access detection),
frozen dependency allowlists across all dependency tables, no-shell plus
`--`/local-path argv guards on every production ffmpeg/ffprobe spawn site
(fail-closed site allowlist), sampling argv specifics and mpv isolation.
Nine registry entries moved to `enforced` citing the script.

Float-boundary/forbidden-panic static guard was not wired: `nle-core`
legitimately uses `f64` effect params and validated `expect`/`unreachable`
paths, while typed refusals are covered by checked/hostile tests; a cheap
grep would only false-positive. Reclassified as rationale/test coverage
rather than a Slice 1 static guard.

Review fixes folded in: scan every production spawn site, multi-line/tainted
and `File::open` expert nile-owned checks, target/build dependency tables and
allowed workspace deps, path-qualified `expert.json` and derived expert binary
names, sampling flag assertions (no stale citation), narrowed expert ffmpeg
message false-positive, and docs/ticket naming + float/panic decision.

Verification: `scripts/standards-boundaries.sh --self-test` and live check,
shellcheck, `scripts/standards.sh` (426 rules, 42 enforced on the rebased main
tree), `scripts/doc-budget.sh`, `scripts/docs-paths.sh`, and full
`scripts/check.sh` (`4099 passed, 0 failed, 0 ignored`: 3288 default + 811
headless; demo passed; project v30/history v33).
Review findings F01.1–F01.12 fixed on the branch before close:
parameterized/multi-line taint parsing, expert variable/shell ffmpeg spawn
checks, per-spawn argv guard checks in multi-spawn files, and the 43 remaining
enforceable rules reassigned from this done ticket to
`T-20261217-standards-boundary-followups` with a done-ticket registry guard.
