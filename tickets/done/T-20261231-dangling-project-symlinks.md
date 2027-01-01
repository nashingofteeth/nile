kind: ticket
status: done
area: tooling
branch: fix/dangling-project-paths

# Refuse dangling project symlinks in detect and import

## Context
The S13 audit fixed `cmd/project/init.rs` to use `symlink_metadata` so a
dangling or looping project symlink is not overwritten as absent. Review noted
the same `Path::exists()` gap in `detect-edits` and `prepare_import`.

## Acceptance
- [x] `detect-edits` and `prepare_import` refuse an existing dangling/looping
      project symlink without `--force` and leave the symlink untouched.
- [x] Unit/integration guards cover both paths.
- [x] Focused suites, clippy, fmt, budgets, standards and tickets pass.

## Plan
Replace `project_path.exists()` with `std::fs::symlink_metadata(project_path).is_ok()`
in both sites with the same rationale as `cmd_init`; add import unit test and
`behaviour_detect` symlink test.

## Outcome

Replaced `project_path.exists()` with `symlink_metadata(...).is_ok()` in
`cmd/detect.rs` and `cmd/import/mod.rs` (shared by EDL/OTIO/ATEM imports) with
the `init` rationale. Guards: `cmd::import::tests::prepare_import_refuses_a_dangling_project_symlink`
and `behaviour_detect::detect_edits_refuses_a_dangling_project_symlink`.
Focused `behaviour_detect` 6 passed and `cmd::import::tests` passed; clippy,
fmt, line/complexity/doc budgets, standards and diff check pass.
