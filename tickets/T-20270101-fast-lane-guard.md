kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Enforce the fast-lane hard rules

## Context
`docs/fast-lane.md` states hard rules that are still prose or advisory: never
push `fast`; never merge a fast commit without a harden batch; every fast
commit carries a `Fast-Lane: true` trailer; the harden PR/merge message names
`Validated-Fast-Tip: <sha>`. `scripts/fast.sh` adds the trailer on its own
commits, but a manual commit in the fast worktree can omit it; `harden.sh`
does not validate trailers or the validated tip; and `.githooks/pre-push` only
warns when a push leaves unvalidated fast commits.

## Acceptance
- [ ] `.githooks/pre-push` refuses a push of the local `fast` branch (or any
      ref other than `harden/*`/normal feature branches while unpushed fast
      commits exist) instead of warning; `harden/*` pushes still pass.
- [ ] Fast-lane validation (pre-push and/or `scripts/harden.sh`) refuses a
      fast commit range whose commits lack the `Fast-Lane: true` trailer, and
      `harden.sh` refuses to harden a fast tip mismatch and prints/embeds the
      exact `Validated-Fast-Tip: <sha>` for the merged fast tip.
- [ ] A guard/check validates an existing harden merge/PR message carries
      `Validated-Fast-Tip: <sha>` matching the hardened fast tip, or documents
      the branch-protection limit where a script cannot gate GitHub merges.
- [ ] `scripts/tests/test_fast_lane_contract.py` uses temporary git repos and
      a stub gate to cover blocking `fast` push, allowing `harden/*` push,
      missing/wrong trailer, clean fast range, stale/mismatched validated tip
      and harden message check; `scripts/fast.sh --status`/`--sync` behavior
      and existing fast-lane tests stay green.
- [ ] `scripts/shellcheck-targets` includes changed hooks/scripts and
      shellcheck passes; `scripts/check.sh --docs` passes.

## Plan
- Keep the lane local-only: make the pre-push refusal explicit and
  `--no-verify`-bypassable as git requires, with no network access.
- Centralize trailer/range validation so pre-push and `harden.sh` use the same
  check; fail before creating a harden worktree when the fast batch is invalid.
- Test against temp repos with fake `fast`/`harden/*` refs and a stubbed gate;
  update `docs/fast-lane.md` only where the hook behavior changes.

## Outcome
