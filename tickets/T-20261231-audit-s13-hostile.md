kind: ticket
status: active
area: tooling
branch: fix/audit-s13-hostile
parent:
blocked-by:

# Fix S13 hostile CLI, project and guard-citation findings

## Context
The 2026-12-31 S13 audit of hostile I/O, project validation coverage and
guard citations found eight issues:
- F13.1 `init` uses `path.exists()`, so a dangling/looping project symlink is
  treated as absent and replaced by a regular file without `--force`.
- F13.2 non-UTF-8 `trim` coverage only passes a non-UTF-8 output path; the
  input-path refusal half of `cmd/media.rs` is unpinned.
- F13.3 zero-byte media coverage omits `import-otio` and saved-project
  `still`/`frames` refusals.
- F13.4 cross-track duplicate-id coverage only clones a clip track;
  clip/transition and transition/transition collisions across tracks are
  unpinned.
- F13.5 `add --out` under one frame (a normal asset's accepted sliver drop)
  is unpinned, unlike the sub-frame refusal cases.
- F13.6 `PITFALLS.sequences.011` cites tests that do not assert cross-track
  uniqueness or clip/transition sharing; the real guards are in
  `project/tests/validate.rs`.
- F13.7 `PITFALLS.analysis.071` omits the protocol/cache tests covering
  relative paths, escaping stage names and mismatched mode/fields.
- F13.8 `PITFALLS.analysis.033` omits the hidden analyzer/external task wire
  guards in `hostile_analysis.rs` and `serve_analysis_run.rs`.

## Acceptance
- [ ] F13.1: `init` refuses a dangling or looping project symlink without
      `--force` via symlink-aware existence checking; pinned by
      `init_refuses_a_dangling_project_symlink`.
- [ ] F13.2: non-UTF-8 `trim` input path refuses with the exact path message
      before probing; existing output-path test stays.
- [ ] F13.3: zero-byte media guards cover `import-otio` and saved-project
      `still`/`frames` refusals consistently.
- [ ] F13.4: cross-track clip/transition and transition/transition duplicate
      ids are refused by validation, with control fixtures that otherwise
      satisfy invariants.
- [ ] F13.5: sub-frame `add --out` on a normal asset is pinned as an accepted
      sliver drop with no crash or invalid project.
- [ ] F13.6–F13.8: registry `enforced_by` citations name real existing tests
      per S21 syntax, pinned by contract tests; `standards.sh` passes.
- [ ] Focused CLI/core tests, clippy/fmt/line/complexity/doc/standards/
      tickets/docs-paths/diff checks pass; quick gate left to primary.

## Plan
- Use `symlink_metadata` in `cmd_init` and add unit coverage for dangling and
  looping symlinks.
- Add the non-UTF-8 trim input guard beside the existing hostile audit
  coverage and extend zero-byte tests with OTIO import plus still/frames.
- Add transition fixtures in `project/tests/validate.rs` for cross-track
  collisions and assert unique-id controls pass `validate`/`invariants`.
- Pin sub-frame `add --out` sliver-drop behavior in the hostile audit test.
- Replace stale registry citations and pin the exact tests in the standards
  maintenance contract tests.

## Outcome
- Pending.
