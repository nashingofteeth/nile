kind: ticket
status: proposed
area: mpv-ffmpeg
branch:
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 3: preview, proxy and cache invalidation

## Context
Preview EDL/proxy window planning and preview compilation currently refuse
nested sequences; child sequence edits must also invalidate parent previews.

## Acceptance
- [ ] Preview window/composite planning and proxy graph/render paths use the
      flatten resolver for nested segments (including trimmed nested windows),
      while `edl://` still serves only raw windows and proxies nested spans
      when needed.
- [ ] Proxy/preview cache keys include referenced child sequence content/state
      or a dependency digest so editing a nested child invalidates parent
      preview/proxy caches; no stale nested frames.
- [ ] Tests cover nested preview window readiness/EDL fallback, proxy render
      parity against flat equivalent, child-edit invalidation and typed refusals
      for incompatible settings/transitions at cuts; docs/standards updated;
      quick/full gate pass.

## Plan
Replace `PreviewError::NestedSequence`/`ProxyError::NestedSequence` paths with
flatten-based planning, then extend hash/watcher dependencies.

## Outcome
