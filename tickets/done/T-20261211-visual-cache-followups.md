kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
area: analysis           # docs/pitfalls/<area>.md, or tooling | docs
branch: fix/visual-cache-followups
parent:
blocked-by:

# Visual-cache follow-ups: any sequence, owned manifest, safe prune

## Context
The audit-remediation pass closed the `nile frames --cache` panic and added a
prune, but four edges from the audit's deferred list remain:

- `clip_window` searches only the active sequence, so a clip in another
  sequence cannot be addressed at all (the cache key already carries `seq-N`;
  segment ids repeat per sequence, so a selector is needed).
- `--manifest PATH` can move the cache manifest outside the entry; the entry
  then has no authority file, and `cache prune`/readers cannot see it.
- `prune_stale_frames` runs for a plain `--out DIR` too and deletes any
  `frame_*.ppm` there that the manifest does not list — a user directory is
  not ours to prune.
- Concurrent `nile frames --cache` runs can prune each other's stills. Every
  run rewrites the whole entry, so a lock is not needed; the gap is that a
  read after a partial prune is not documented as "the manifest is the
  snapshot; missing files mean re-run".

## Acceptance
- [x] `--clip N --sequence ID` finds a clip in a non-active sequence, and the
      manifest/cache path record the owning `sequence` (a `seq-2-clip-N` test
      with two sequences and their own fps).
- [x] `--manifest` is refused with `--cache` (the entry owns its manifest).
- [x] A plain `--out` run never deletes a user's `frame_*.ppm`.
- [x] `docs/pitfalls/analysis.md` states the concurrent-prune contract.
- [x] Focused tests; full gate on the branch and again on `main` after merge.

## Plan
1. Add `--sequence ID` (default active, requires `--clip`); resolve the clip on
   that sequence, record its id and fps, and keep `clip_position` on its
   tracks.
2. Refuse `--cache --manifest`; keep `--manifest` free for `--out` runs.
3. Gate `prune_stale_frames` on `args.cache`.
4. Tests: second-sequence clip + cache key, manifest refusal, user still
   survival; document the read-after-prune contract.

## Outcome
Merged to `main` as `2ed13e74` (`Merge fix/visual-cache-followups:
sequence-aware frames cache`); the branch was reviewed and deleted. Full gate
on `main`: 3406 passed / 0 failed (default 2759 + headless 647).

The review found and fixed: `--sequence` silently ignored without `--clip`,
a second-sequence test that never left sequence 2 active, and the missing
test-plan index. One pre-existing flake
(`tui::tests::render::dump::the_dump_carries_the_saved_undo_history`) failed
once under the full suite and passed 20/20 reruns; untouched by this slice.
