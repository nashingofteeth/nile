kind: ticket
status: active
area: tooling
branch: fix/measure-code-scan
parent:
blocked-by:

# Fix the measure-code function-scan sanity check

## Context
`scripts/measure-code.sh` aborts on every run on current main with
`measure-code: function scan missed crates/nle-cli/src/main.rs`. Its only
sanity check requires `fn main` to appear in `worst`, which holds only
functions of 100+ lines — true when the tool landed
(`T-20261212-code-parity-harness`), but `d06d3b30` split `main` to ~30 lines.
The script now exits before printing any measurement, so the per-crate
production/test counts, public items, dead-code allowances and line-budget
status it exists to report are unavailable. There is also no test guarding the
scanner against this kind of rot.

## Acceptance
- [ ] `scripts/measure-code.sh` exits 0 on the current tree and prints the
      per-crate production/test table, public-item counts, dead-code
      allowances and line-budget status.
- [ ] The function-scan sanity check verifies the scanner itself (a synthetic
      fixture with a long braced function and a `fn` signature with no body)
      instead of requiring a real function to be 100+ lines; a real-tree check
      confirms `fn main` in `crates/nle-cli/src/main.rs` was seen at any
      length.
- [ ] `scripts/tests/test_measure_code_contract.py` (run by
      `python3 -m unittest discover -s scripts/tests -p 'test_*.py'`) invokes
      the script in the repo and fails if the scan misses a top-level
      function; passes on current main.
- [ ] The script remains read-only and stdout-only per its header; `shellcheck`
      via `scripts/shellcheck-targets` still passes.

## Plan
- Collect every scanned production function (not only the ≥100-line `worst`
  list) and base the real-tree check on that set, so shorter functions no
  longer break the guard.
- Add an inline synthetic-source fixture exercising the brace scanner
  (`fn body { ... }` counted; `fn sig(...);` and strings/comments with braces
  ignored) so the scanner logic is checked independently of repo shape.
- Add the Python contract test under `scripts/tests/` using `subprocess` to
  run the script from the repo root and assert exit status/output markers.
- Run `scripts/measure-code.sh`, the focused unittest and the maintenance
  gate before closing.

## Outcome
