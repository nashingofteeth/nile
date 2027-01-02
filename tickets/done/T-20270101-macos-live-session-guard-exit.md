kind: ticket
status: done
area: tooling
branch: fix/macos-live-session-guard
parent:
blocked-by:

# macOS CI live-session guard exits 1 after an expected refusal

## Context
CI run 53212537737 (`main` at `064a53ba`) failed the macOS `check` job in the
`Live-session guard` step while the Linux job and docs passed. The step's
first call passed; the second `./scripts/refuse-live-session "$sandbox/nile.json"`
printed the expected `refusing: a live nile serve (pid ...)` message, then the
step ended with `Process completed with exit code 1` without printing the
`a live serve.lock did not refuse` failure line. The workflow snippet (both
jobs) does:

```sh
if ./scripts/refuse-live-session "$sandbox/nile.json"; then ... exit 1; fi
kill "$pid" 2>/dev/null || true
trap 'kill "$pid" 2>/dev/null; rm -rf "$sandbox"' EXIT
```

The `EXIT` trap runs `kill` without `|| true` under `bash -e`; on macOS's
bash 3.2 a failed second kill can turn the step exit status into 1 (local
bash 5 returns 0). The same snippet is duplicated in `.github/workflows/check.yml`
for Linux and macOS. Unrelated to the slice that was merged (no skill step ran
in that job).

## Acceptance
- [x] `.github/workflows/check.yml` has one shared, deterministic live-session
      guard step (or a script under `scripts/` with a self-test) whose EXIT
      cleanup uses `kill "$pid" 2>/dev/null || true` (or waits/reaps the
      child) and exits 0 after the expected refusal on bash 3.2 and bash 5.
- [x] A local test reproduces the trap/second-kill path and proves exit 0
      (the real script now always exercises trap cleanup).
- [x] The macOS CI job passes on a rerun (`check` run 53222553071 on `1a88c1a7`).

## Plan
- Prefer moving the snippet into `scripts/tests/` or a small checked script so
  Linux and macOS jobs share it and the self-test can run both refusal paths.
- Rust concept to teach (if Rust is touched): none required; this is shell
  exit-status/trap behavior under `set -e`.

## Outcome

Moved the duplicated workflow snippet into `scripts/live-session-guard` and
called it from both Linux and macOS jobs; the EXIT trap now ignores a failed
second kill (`kill ... || true`) and waits for the child. Added
`GateWorkflowContract.test_live_session_guard_script_handles_clean_refusal_and_exit_cleanup`
and updated the workflow contract assertions; the test runs the executable as
CI does, verifies the live refusal, and confirms the EXIT-trap child is reaped.
`scripts/tests/test_gate_workflow_contract.py` 18 tests pass; the script itself
exits 0 after the expected refusal and cleans up. Ticket updated in commit
range `412f3529..HEAD`; quick gate (`scripts/check.sh --quick`): 5,236
passed, 0 failed, 0 ignored; merged into `main`; macOS `check` CI run
53222553071 passed the shared `Live-session guard` step on bash 3.2.
