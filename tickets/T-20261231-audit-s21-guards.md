kind: ticket
status: active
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
- [ ] F01.1: `scripts/standards-boundaries.sh` rejects `Path` filesystem probes
      in nle-protocol production sources, with bash self-test and Python
      `test_boundary_guard_rejects_protocol_path_probe`.
- [ ] F01.2: expert production scans include `experts/*/build.rs` and other
      non-test Rust sources, with bash self-test and Python
      `test_boundary_guard_scans_expert_build_scripts` seeding `build.rs` with
      ffmpeg spawn and `.nile` read.
- [ ] F01.3: nle-core purity rejects `std::process::exit`, runtime `std::env`
      paths and `std::io` stdin/stdout/stderr without flagging macros or pure
      code, with bash self-test and Python
      `test_boundary_guard_rejects_core_env_and_stdio`.
- [ ] F01.4: registry test citations name a real `#[test]` function in the
      cited file (`test:path::fn`), all 408 enforced rules updated, bash
      self-test updated, and Python
      `test_registry_enforced_by_citations_name_real_tests`.
- [ ] F01.5: frozen dependency check rejects git/registry sources, external or
      escaping path sources, and any `[patch.*]` table while permitting
      internal workspace crate path deps; bash self-tests and Python
      `test_boundary_guard_rejects_dependency_source_overrides`.
- [ ] Focused self-tests, maintenance contract suite and live guards pass.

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
