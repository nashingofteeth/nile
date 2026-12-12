kind: ticket
status: proposed
area: tooling
branch:
parent: T-20261212-code-reduction-parity
blocked-by: T-20261212-code-parity-harness, T-20261212-test-support

# Collapse the `*_on` edit twins (only if it reads better)

## Context

`nle-core` exports 36 `_on` functions for track-scoped edits, each with a
plain first-video-track wrapper:

```rust
pub fn trim_in(project: &Project, playhead: f64) -> Result<Batch, EditError> {
    trim_in_on(project, video_track_index(project)?, playhead)
}
```

The duplication is small per function (3–8 lines) but the API surface is
large: `edit/mod.rs` re-exports ~50 names, and a reader must know which twin
to call. The `_on` rule itself is an invariant (`AGENTS.md`: new ops take the
track index; a stale index returns `TrackNotFound`), so the fix is not to
merge the semantics — only the forwarding.

This is the droppable slice. Do it only if a macro is shorter *and* clearer.

## Acceptance

- [ ] The trim/clip/extend edit tests are green, including the blend-boundary
      and leading-gap cases.
- [ ] The exported API is unchanged, or every removed name is listed in
      `## Outcome`; no caller outside `nle-core` breaks.
- [ ] Net code lines are down ≥100 against the T1 measurement, or the ticket
      is closed `dropped` with the measurement.
- [ ] If a macro lands, `docs/rust-notes.md` gets one entry covering the
      visibility/expansion gotcha it hit.

## Plan

1. Count the exact ceiling: sum the wrapper bodies. If it is under ~100
   lines, stop here and record "not worth it" instead of writing machinery.
2. Try one forwarding macro on the trim family:
   `first_video_track!(trim_in, trim_in_on, (project, playhead));` or a
   `TrackScope::First` helper. The macro must preserve the doc comment and
   the exact signature; readers should not need to expand it.
3. Review the diff as prose: if the macro hides which arguments are
   forwarded or makes `cargo doc` worse, revert and drop the slice.
4. Apply to the clip and extend families only if step 2 is clearly better;
   leave low-count families explicit.
5. Keep the `_on` functions as the real implementation and the plain names as
   the only generated wrappers — do not generate the `_on` side.

**Rust teaching point:** forwarding macros versus explicit wrappers;
monomorphization versus macro expansion; explicit API surface as
documentation; when a tiny macro is not worth the indirection.

## Outcome

Pending.
