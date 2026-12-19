kind: ticket
status: done
area: tooling
branch: fix/baseline-tests
parent:
blocked-by:

# Fix clip-expert crop feedback shift sign

## Context

On clean `main` at `04df731c` (and `dde6c0d6`), the clip-expert test
`experts/clip/tests/feedback.rs::crop_notes_keep_each_shots_source_window`
fails deterministically:

```
cargo test --locked -p clip-expert --test feedback crop_notes_keep_each_shots_source_window
```

Root cause: `pool_media_dir` (`crates/nle-cli/src/cmd/import/media.rs`)
pools directory entries in `read_dir` order. On this filesystem `cam_b.mp4`
becomes asset 1 and `cam_a.mp4` becomes asset 2, so the corrections for the
1 s and 3 s notes are correct but asset ids differ from the test's assumption
(which depends on alphabetical/EDL order). `expand_import_paths` already sorts
directory media; EDL/OTIO pooling does not.

## Acceptance

- [x] `pool_media_dir` pools candidates in deterministic sorted canonical-path
      order before validation/probing, guarded by an import test that creates
      files in reverse alphabetical order and asserts asset order.
- [x] `cargo test --locked -p clip-expert --test feedback
      crop_notes_keep_each_shots_source_window` passes on `main`.
- [x] The left/right crop-note sign mapping stays pinned by the existing
      feedback test (or a clearer focused test).

## Plan

- Sort the candidate list by canonical path in `pool_media_dir`, matching
  `expand_import_paths`.
- Add a behaviour import test with two media files created out of order and
  assert their pooled asset ids follow sorted paths.
- Run the failing clip-expert test and then the full gate.

## Outcome

Implemented on `fix/baseline-tests`: `pool_media_dir` sorts `(original,
canonical)` candidates by canonical path before validation and probing, so
EDL/OTIO media scans assign asset ids deterministically across filesystems.
New `edl_import_pools_media_in_sorted_path_order` covers this in
`crates/nle-cli/tests/behaviour_import.rs`.

Verification: the previously failing clip-expert feedback test passes;
focused import test passes; full `CHECK_SKIP_INSTALL=1 scripts/check.sh`
passes: **4,229 passed, 0 failed, 0 ignored** (3,380 default + 849 headless),
release build and demo passed.
