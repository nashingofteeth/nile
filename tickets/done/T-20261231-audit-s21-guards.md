kind: ticket
status: done
area: tooling
branch: fix/audit-s21-guards
parent:
blocked-by:

# Close the audit S21 standards and boundary guard gaps

## Context
The 2026-12-31 audit of S21 found five guard gaps: nle-protocol purity does not
block `Path` filesystem probes (F01.1); expert scans cover only `src/**/*.rs`
and skip `build.rs` (F01.2); nle-core purity misses `std::process::exit`,
runtime `std::env` access and `std::io` stdio handles (F01.3); registry
`enforced_by` test citations only prove a file path contains some test marker
(F01.4); and the frozen dependency check inspects package names while ignoring
dependency sources and `[patch.*]` overrides (F01.5).

## Acceptance
- [x] F01.1: `scripts/standards-boundaries.sh` rejects `Path` filesystem probes
      in nle-protocol production sources, with bash self-test and Python
      `test_boundary_guard_rejects_protocol_path_probe`.
- [x] F01.2: expert production scans include `experts/*/build.rs` and other
      non-test Rust sources, with bash self-test and Python
      `test_boundary_guard_scans_expert_build_scripts` seeding `build.rs` with
      ffmpeg spawn and `.nile` read.
- [x] F01.3: nle-core purity rejects `std::process::exit`, runtime `std::env`
      paths and `std::io` stdin/stdout/stderr without flagging macros or pure
      code, with bash self-test and Python
      `test_boundary_guard_rejects_core_env_and_stdio`.
- [x] F01.4: registry test citations name a real `#[test]` function in the
      cited file (`test:path::fn`), all 408 enforced rules updated, bash
      self-test updated, and Python
      `test_registry_enforced_by_citations_name_real_tests`.
- [x] F01.5: frozen dependency check rejects git/registry sources, external or
      escaping path sources, and any `[patch.*]` table while permitting
      internal workspace crate path deps; bash self-tests and Python
      `test_boundary_guard_rejects_dependency_source_overrides`.
- [x] Focused self-tests, maintenance contract suite and live guards pass.

## Plan
- Add protocol Path probe patterns, extend expert source discovery to all
  non-test expert Rust sources, and add core exit/env/stdio patterns.
- Validate every dependency spec source and reject patch tables in all
  workspace manifests; allow paths only when they resolve to the expected
  internal crate directory.
- Extend `standards.sh` test-ref validation to `test:path::fn`, rewrite all
  registry test citations to real test symbols, and update contract tests.
- Add bash/Python fixtures for each finding, then run the focused gates and
  record totals; quick gate is left for the primary session after merge.

## Outcome
- Branch `fix/audit-s21-guards`, commits `ebf95519` (claim),
  `9fb968d7` (boundary purity/expert/dependency guards), `fb872232`
  (enforced_by test symbols), plus this ticket-close commit.
- F01.1: nle-protocol purity rejects `Path` filesystem probes (`exists`,
  `try_exists`, `is_file`, `is_dir`, `metadata`, `canonicalize`,
  `symlink_metadata`, `read_link`) with a bash self-test fixture and Python
  `test_boundary_guard_rejects_protocol_path_probe`.
- F01.2: expert production scan walks every non-test Rust source under
  `experts/` (including `build.rs`) instead of only `src/**/*.rs`; bash
  self-test and Python `test_boundary_guard_scans_expert_build_scripts` seed
  `experts/clip/build.rs` with an ffmpeg spawn and `.nile` write.
- F01.3: nle-core purity rejects `process::exit`/group imports, runtime
  `env::{current_dir,temp_dir,var,args,set_var,remove_var}` paths/imports and
  `io::{stdin,stdout,stderr}` while allowing `env!`/`option_env!` and
  `std::io::Error`; bash self-tests and Python
  `test_boundary_guard_rejects_core_env_and_stdio` cover both refusal and the
  macro/error-type allowance.
- F01.4: `test:` citations now require `test:path::fn` and validate that `fn`
  is a real `#[test]`-annotated function in the file. All 1,458 test citations
  in the 408 enforced rules were rewritten to real test functions; bash
  self-test covers missing, helper and unnamed test refs; Python
  `test_registry_enforced_by_citations_name_real_tests` re-checks every
  citation.
- F01.5: the dependency check rejects `git`, `registry`, non-string or
  escaping/external `path` sources, internal paths pointing at the wrong crate
  and any `[patch.*]` table in workspace or member manifests, while keeping
  existing internal workspace path dependencies valid. Bash self-tests and
  Python `test_boundary_guard_rejects_dependency_source_overrides` cover each
  source override and both patch locations.
- Verification observed: `bash scripts/standards-boundaries.sh --self-test`
  and live run pass; `bash scripts/standards.sh --self-test`, live and
  `--report` pass (`434 rules (408 enforced, 0 enforceable, 0 code-shape,
  26 rationale)`); `python3 -m unittest
  scripts/tests/test_standards_maintenance_contract.py` passed 37 tests and
  all eight `scripts/tests/test_*.py` modules passed individually;
  `bash -n` on both scripts, `scripts/tickets.sh check`, `scripts/line-budget.sh`,
  `scripts/doc-budget.sh` (31 docs, 4682 lines) and `git diff --check` pass.
- Not done: quick gate (`scripts/check.sh --quick`) was not run per the
  slice instruction; it is pending the primary session after merge.
- Quick gate (`scripts/check.sh --quick`): 5,071 passed, 0 failed, 0 ignored.
- Review follow-up (commit `e5d5e400`, ticket follow-up): fixed all six
  review findings. Core purity now catches aliased env/io/process modules,
  glob/direct imports and `vars`/`vars_os`/`current_exe`/`set_current_dir`;
  protocol Path probes cover UFCS (`Path::exists`/`try_exists`/`is_file`/
  `is_dir`/`metadata`) while non-path `.metadata()` stays allowed; dependency
  checks reject `[replace]` and `.cargo/config.toml`/`.cargo/config`
  `[source.*]`/`replace-with`/`git` overrides; standards test-symbol
  validation uses a length-preserving Rust comment/string/char scanner so
  doc/comment/string ghost tests fail and block-comment/string-attribute
  tests pass; 71 mismatched citations were remapped within their original
  path lists (AGENTS.23 now cites pool source marks, filmstrip pool-open,
  parse_track boundary, timeline shorter-track pad and edit track-zero) and
  locked by `test_agents_23_cites_pool_and_gap_guards`; expert source
  discovery uses repo-relative test paths so an ancestor `tests` directory
  cannot hide `experts/clip/build.rs`.
- Review follow-up verification observed: boundary and standards self-tests
  and live runs pass; standards report is unchanged at 434 rules (408
  enforced, 0 enforceable, 0 code-shape, 26 rationale); maintenance contract
  suite passed 40 tests and all eight `scripts/tests/test_*.py` modules
  passed; `tickets.sh check`, `line-budget.sh`, `doc-budget.sh` (31 docs,
  4682 lines) and `git diff --check` pass. Quick gate is pending the primary
  session after merge.
