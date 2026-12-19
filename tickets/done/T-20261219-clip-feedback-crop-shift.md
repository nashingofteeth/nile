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

- [x] `pool_media_dir` pools candidates in deterministic sorted media-entry
      path order (the same key as `expand_import_paths`) before
      validation/probing, guarded by an entry-order unit test and an import
      behaviour test creating files in reverse order.
- [x] `cargo test --locked -p clip-expert --test feedback
      crop_notes_keep_each_shots_source_window` passes on `main`.
- [x] The left/right crop-note sign mapping stays pinned by the existing
      feedback test (or a clearer focused test).

## Plan

- Sort the candidate list by the directory-entry path (not canonical target)
  in `pool_media_dir`, matching `expand_import_paths`, and unit-test the pure
  ordering helper over injected unsorted candidates whose canonical targets
  sort differently.
- Add a behaviour import test with two media files created out of order and
  assert their pooled asset ids follow sorted paths.
- Run the failing clip-expert test and then the full gate.

## Outcome

Implemented on `fix/baseline-tests`: `pool_media_dir` calls
`sort_pool_candidates` to sort `(original, canonical)` candidates by the
original directory-entry path before validation and probing, matching
`expand_import_paths`, so EDL/OTIO media scans assign asset ids deterministically
across filesystems and symlinked names. Unit test
`pool_candidates_sort_by_media_name_not_canonical_target` guards the key over
injected unsorted entries; `edl_import_pools_media_in_sorted_path_order` in
`crates/nle-cli/tests/behaviour_import.rs` covers the import path.

Review follow-up: extracted `sort_pool_candidates` and unit-tested it over
unsorted injected entries whose canonical targets sort the other way, so the
ordering guard does not depend on filesystem `readdir` order.

Verification: the previously failing clip-expert feedback test passes;
focused import/unit tests pass; full `CHECK_SKIP_INSTALL=1 scripts/check.sh`
passes: **4,231 passed, 0 failed, 0 ignored** (3,381 default + 850 headless),
release build and demo passed.
