kind: todo
status: proposed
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
- [ ] Either a no-replace publish on a link-less filesystem, or the platform
  limit is documented; a test pins whichever behaviour ships.
