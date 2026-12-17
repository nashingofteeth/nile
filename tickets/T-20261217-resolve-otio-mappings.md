kind: ticket
status: active
area: otio
branch: feat/resolve-otio-mappings
parent:
blocked-by:

# Map Resolve OTIO dissolves and sequence markers

## Context

`nile export-otio` now hands a sequence to DaVinci Resolve, including speed
via `LinearTimeWarp`, but transitions and marker annotations still export as
typed lossy placeholders. Resolve 21.0.2 is available locally for a real OTIO
import smoke test, and its own OTIO uses `Transition.1` (`SMPTE_Dissolve`) and
`Marker.2` on the top-level `Stack.1`. Map the faithful subset and keep every
other case typed lossy instead of approximating silently.

## Acceptance

- [ ] A sequence point marker (`AnnotationKind::Marker` with
  `Anchor::Sequence`) exports as a `Marker.2` on the top-level `tracks`
  `Stack.1`: `name` is its title (empty for a bare marker), `color` is
  `BLUE`, and `marked_range` starts at the exact sequence-fps time with zero
  duration. Strict export accepts mapped sequence markers; notes,
  expectations, range/source-anchored markers and other annotations stay
  omitted/lossy as before.
- [ ] A video-track `TransitionKind::Dissolve` between two immediate clip
  neighbours whose sides are contiguous clip spans at the neighbours' rates
  maps to a standard `Transition.1` (`SMPTE_Dissolve`) between those clips.
  The transition duration is split into whole-frame `in_offset`/`out_offset`
  values, the neighbours carry the matching source-range extension, and the
  track's timeline length and transition span are unchanged. `FadeBlack`,
  black-sided, edge/transition-only and non-contiguous/mismatched transitions
  stay typed lossy same-length gap placeholders; `--strict` still refuses
  them.
- [ ] Core `otio_export` tests pin both mappings (including odd-frame dissolve
  split, timeline-length/span preservation, continuity refusal and bare/titled
  markers), and a CLI `behaviour_export_otio` test exports a project with a
  dissolve and a sequence marker through `--strict`.
- [ ] Resolve 21.0.2 smoke confirms the dissolve imports as Cross Dissolve
  with the expected transition span and exact timeline end and sequence point
  markers appear in Resolve's timeline `GetMarkers` with their title/time
  (point duration); results and residual limits are recorded in
  `docs/pitfalls/otio.md` and the Outcome.

## Plan

- Keep export read-only and pure in `nle-core/src/otio_export.rs`:
  - Emit `Marker.2` entries on the `tracks` Stack for sequence-anchored
    markers of the selected sequence, ordered by annotation order/time.
  - Pre-classify clip-to-clip dissolves on video tracks, then build the
    track children: a mapped dissolve splits its whole-frame duration into
    `in = frames / 2` (floor) and `out = frames - in`; the left clip grows by
    `in` timeline frames at its speed and the right clip's source start moves
    back by the `out` span at its speed. Emit `Transition.1` with those
    offsets; keep track positions and duration identical. Validate side
    asset/continuity/rate/effects and whole-frame duration so a hostile or
    foreign blend stays lossy rather than becoming a wrong edit.
- Update `LossyKind::{Transition, Marker}` docs/display wording to name the
  unmapped subset; keep every existing strict/lossy path.
- Document the new export rules and Resolve smoke findings in
  `docs/pitfalls/otio.md`, `README.md`/`docs/cli.md` where needed, and close
  this ticket with commit/verification/smoke details.
- Rust concept: model transitions as a pure timeline-to-OTIO projection that
  splits overlap offsets across neighbours; `Option` eligibility keeps the
  decision separate from JSON emission, and checked rational arithmetic keeps
  hand-edited blends from panicking or drifting.

## Outcome
