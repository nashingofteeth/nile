kind: ticket
status: done
area: mpv-ffmpeg
branch: feat/nested-flatten-preview
parent: T-20270101-nested-flatten-core
blocked-by: T-20270101-nested-flatten-core

# Nested rendering slice 3: preview, proxy and cache invalidation

## Context
Preview EDL/proxy window planning, proxy graphs/stills/streams, the preview
audio master and cache keys previously refused nested sequences or ignored
child content; child sequence edits must invalidate parent previews.

## Acceptance
- [x] Preview window/composite planning and proxy graph/render paths use the
      flatten resolver for nested segments (including trimmed nested windows
      and recursion), while `edl://` still serves only raw windows and proxies
      nested spans when needed.
- [x] Proxy/preview cache keys include referenced child sequence content/state
      or a dependency digest so editing a nested child invalidates parent
      preview/proxy caches; no stale nested frames.
- [x] Tests cover nested preview window readiness/EDL fallback, proxy render
      parity against flat equivalent, child-edit invalidation and typed refusals
      for incompatible settings/transitions at cuts; docs/standards updated.

## Plan
Replace `PreviewError::NestedSequence`/`ProxyError::NestedSequence` paths with
flatten-based planning, then extend hash/watcher dependencies.

## Outcome
Implemented in commit `5f19881c` (docs/standards/ticket follow-up commit).

- Preview/composite/window planning, proxy graphs (`composite_proxy_with`,
  `slice_tracks`, `trim_segment`), `proxy_for_with`, stills, streams and the
  preview audio master resolve the active sequence through
  `proxy::flatten_active` -> `nle_core::flatten_sequence`. Plain raw nested
  child leaves flatten into ordinary raw EDL windows (trim window applied, no
  proxy); nested content needing effects/retime/text/adjustments/transitions,
  overlays or audio mixes proxies/spans by the normal flat rules. An unresolved
  `Segment::Sequence` still reports `needs_proxy == true` and takes the proxy
  path instead of an EDL entry.
- Flattening happens before `without_post` so child settings still match the
  parent's post, then proxies clear audio post on the flat view. `ensure_audio_master`
  flattens and renders child audio tracks mixed into the continuous master.
- `proxy::hash_nested_dependencies` appends a recursive digest of referenced
  child sequence content/state (settings except audio post, timeline JSON, each
  nested id/target/trim window, stack-guarded recursion) to proxy, span, still
  and audio-master keys; only nested timelines hash it, so flat keys/renders
  stay byte-identical. Editing a child clip or trim window moves parent proxy
  and audio hashes; CLI test proves a child edit beside an unchanged effect
  slice re-renders a fresh proxy instead of reusing stale cache.
- `PreviewError::NestedSequence`/`ProxyError::NestedSequence` are replaced by
  transparent `Flatten(FlattenError)` variants; settings mismatch, transition
  cut/adjacency, missing/self/cyclic refs reach preview/proxy/audio paths typed
  without panic or silent black. TUI still safety (`in_transition`) and stream
  bounds use flattened transitions.
- Watcher/save check: TUI/session foreign-change reload is keyed on project and
  history file stamps; a child edit saves the same project file and changes the
  stamp, while the pure cache keys now also move on child edits (verified in
  unit/CLI tests), so no watcher change was needed.
- Tests added: `crates/nle-cli/src/preview/tests/nested.rs` (raw trimmed EDL,
  proxy window readiness, overlay/audio/text spans, atomic transition,
  typed refusals), `crates/nle-cli/src/proxy/tests/nested.rs` (parity bytes for
  composite/direct/trimmed/recursive proxies, hash invalidation, typed
  refusals), `crates/nle-cli/src/preview/tests/audio.rs` (nested master mix and
  edit invalidation + refusal), `crates/nle-cli/src/tui/tests/preview.rs`
  (nested transition blocks still), `crates/nle-cli/tests/behaviour_nested_preview.rs`
  (`nile edl` nested raw/proxy + child-edit invalidation). Docs
  (`docs/pitfalls/sequences.md` within 41 lines, `docs/pitfalls/mpv-ffmpeg.md`
  within 39, `docs/history.md`), standards rules 045/047 and guards updated;
  rule count unchanged (437 rules: 411 enforced, 26 rationale), so PLAN totals
  unchanged.

Verification: focused preview/proxy/tui/CLI nested suites passed; full
`cargo test --locked` workspace 4,195 passed / 0 failed / 0 ignored; headless
`cargo test --locked -p nile --no-default-features` 1,099 passed / 0 failed /
0 ignored; clippy default + headless `-D warnings`, rustdoc `-D warnings`,
fmt, line/doc/complexity budgets, standards (437), boundaries, docs-paths,
tickets, maintenance/scripts contract tests and `git diff --check` passed.
Quick gate (`scripts/check.sh --quick`) was not run per instruction.

Not done: nested export chunk scheduling remains single-pass (chunk planner
cache keys are export-only and out of slice 3); slice 4 nested report
provenance/OTIO output remains in `tickets/T-20270101-nested-flatten-report-otio.md`.
