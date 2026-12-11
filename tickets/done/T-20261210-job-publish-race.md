kind: todo
status: done
area: render-report
branch:
parent:
blocked-by:

# Close the link-less publish check→rename window

## Context
`jobs/publish.rs` documents the residual: without a hard link, a complete copy
is staged and renamed after a last-moment existence check, so a concurrent
creator between check and rename can be replaced (`rename` has no no-replace
variant in std). The note lists this window.

## Acceptance
- [x] Either a no-replace publish on a link-less filesystem, or the platform
  limit is documented; a test pins whichever behaviour ships.

## Outcome
The platform limit is documented in `docs/pitfalls/protocol.md` (the
check→rename window and why std has no no-replace rename) and in
`jobs/publish.rs`. `jobs/tests/publish.rs::
a_file_that_appears_before_publish_fails_the_job_without_clobbering` pins the
pre-existing-output refusal; the narrow concurrent-creator window is
accepted, not silently claimed closed.
