kind: ticket
status: done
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
- [x] F13.1: `init` refuses a dangling or looping project symlink without
      `--force` via symlink-aware existence checking; pinned by
      `init_refuses_a_dangling_project_symlink`.
- [x] F13.2: non-UTF-8 `trim` input path refuses with the exact path message
      before probing; existing output-path test stays.
- [x] F13.3: zero-byte media guards cover `import-otio` and saved-project
      `still`/`frames` refusals consistently.
- [x] F13.4: cross-track clip/transition and transition/transition duplicate
      ids are refused by validation, with control fixtures that otherwise
      satisfy invariants.
- [x] F13.5: sub-frame `add --out` on a normal asset is pinned as an accepted
      sliver drop with no crash or invalid project.
- [x] F13.6–F13.8: registry `enforced_by` citations name real existing tests
      per S21 syntax, pinned by contract tests; `standards.sh` passes.
- [x] Focused CLI/core tests, clippy/fmt/line/complexity/doc/standards/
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
- Branch `fix/audit-s13-hostile`, base `17530bc9`; commits `faf9193c`
  (claim), `e857fd84` (init symlink refusal), `9f84c23e` (hostile trim,
  zero-byte and sub-frame add guards), `29ee8206` (cross-track duplicate
  segment ids), `ca0eedcc` (S13 registry citations and contract test), plus
  this ticket-close commit.
- F13.1: `cmd_init` now checks `symlink_metadata(path).is_ok()` before the
  atomic save, so dangling and looping project symlinks refuse without
  `--force` and keep their directory entry. Unit guards
  `init_refuses_a_dangling_project_symlink` and
  `init_refuses_a_looping_project_symlink` assert the refusal, preserved
  symlink, no target creation and no state directory.
- F13.2: added `non_utf8_trim_input_path_refuses_before_probing` with a raw
  non-UTF-8 input path and UTF-8 output; it pins exit 1, the exact
  `trim input/output paths must be valid UTF-8 for ffmpeg` message and no
  output file. The original output-path guard in `hostile_io.rs` remains.
- F13.3: `zero_byte_media_detect_edl_and_otio_refuse` adds an OTIO timeline
  pointing at `empty.mp4`; `a_saved_project_with_zero_byte_media_is_refused_cleanly`
  now loops export, still and frames with status 1, no output and a still
  loadable project.
- F13.4: `project/tests/validate.rs` adds
  `validate_rejects_a_clip_and_transition_sharing_an_id_across_tracks` and
  `validate_rejects_a_transition_id_shared_across_tracks`; their controls
  change only the colliding id and assert both `validate` and `invariants`
  pass, alongside the existing clip-clip and same-track clip/transition tests.
- F13.5: `sub_frame_add_out_drops_the_sliver` runs
  `add red.mp4 --in 0 --out 0.001` on the normal 30 fps base, pins exit 0,
  the `holds no whole frame` note, unchanged track segment count and a
  loadable project.
- F13.6–F13.8: `PITFALLS.sequences.011` cites the real `validate.rs` id
  tests, `PITFALLS.analysis.071` adds the protocol/cache citation tests, and
  `PITFALLS.analysis.033` cites the hidden-analyzer handshake, external-task
  wire and allowlist tests. `test_s13_registry_citations_name_real_guards`
  pins them and asserts the stale citations are gone.
- Verification observed: `cargo test --locked -p nle-core --lib` 1,150 passed;
  `cargo test --locked -p nile --bin nile cmd::project::init::tests` 5 passed;
  `cargo test --locked -p nile --bin nile analysis::tests` 27 passed;
  integration tests `hostile_audit_coverage` 13, `hostile_io` 16,
  `hostile_project` 14, `hostile_ids` 3, `hostile_load_invariants` 2,
  `hostile_analysis` 1, `serve_analysis_run` 4 passed; standards maintenance
  contract 48 tests passed; `cargo fmt --all --check`, default and headless
  clippy (`--locked --all-targets -- -D warnings`), rustdoc (`RUSTDOCFLAGS="-D
  warnings" cargo doc --locked --no-deps`), `line-budget`, `complexity-budget`
  (20 entries), `doc-budget` (31 docs, 4,682 lines), `standards` (434 rules:
  408 enforced, 0 enforceable, 0 code-shape, 26 rationale), `docs-paths`,
  `tickets.sh check` and `git diff --check` pass.
- Not done: quick gate (`scripts/check.sh --quick`) left to the primary
  session after merge.
