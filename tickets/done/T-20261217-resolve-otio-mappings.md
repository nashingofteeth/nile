kind: ticket
status: done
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

- [x] A sequence point marker (`AnnotationKind::Marker` with
  `Anchor::Sequence`) exports as a `Marker.2` on the top-level `tracks`
  `Stack.1`: `name` is its title (empty for a bare marker), `color` is
  `BLUE`, and `marked_range` starts at the exact sequence-fps time with zero
  duration. Strict export accepts mapped sequence markers; notes,
  expectations, range/source-anchored markers and other annotations stay
  omitted/lossy as before.
- [x] A video-track `TransitionKind::Dissolve` between two immediate clip
  neighbours whose sides are contiguous clip spans at the neighbours' rates
  maps to a standard `Transition.1` (`SMPTE_Dissolve`) between those clips.
  The transition duration is split into whole-frame `in_offset`/`out_offset`
  values, the neighbours carry the matching source-range extension, and the
  track's timeline length and transition span are unchanged. `FadeBlack`,
  black-sided, edge/transition-only and non-contiguous/mismatched transitions
  stay typed lossy same-length gap placeholders; `--strict` still refuses
  them.
- [x] Core `otio_export` tests pin both mappings (including odd-frame dissolve
  split, timeline-length/span preservation, continuity refusal and bare/titled
  markers), and a CLI `behaviour_export_otio` test exports a project with a
  dissolve and a sequence marker through `--strict`.
- [x] Resolve 21.0.2 smoke confirms the dissolve imports as Cross Dissolve
  with the expected transition span and exact timeline end and sequence point
  markers appear in Resolve's timeline `GetMarkers` with their title/time
  (Resolve reports zero-duration points as 1-frame durations); results and
  residual limits are recorded in `docs/pitfalls/otio.md` and the Outcome.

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

Landed on `feat/resolve-otio-mappings` in `1de6239b` (claim) and
`afdf43d5` (dissolve + sequence marker mapping).

- Sequence point markers (`AnnotationKind::Marker` +
  `Anchor::Sequence`) emit as `Marker.2` entries on the top-level `tracks`
  `Stack.1` (`name` title or empty, `color` `BLUE`, exact sequence-fps
  `marked_range` with zero duration). Notes/expectations stay omitted;
  range/source-anchored markers remain typed-lossy `LossyKind::Marker`;
  `--strict` accepts the mapped point markers.
- Video clip-to-clip `TransitionKind::Dissolve` maps to a standard
  `Transition.1` (`SMPTE_Dissolve`) when sides match the immediate clip
  neighbours' assets, contiguous source ranges, rates and effects and the
  duration is a whole frame count. Whole-frame `in = frames / 2` / `out =
  frames - in` offsets extend the left clip's duration and move the right
  clip's source start back by `out * rate`, keeping track length and
  transition span unchanged. `FadeBlack`, black-sided/edge/transition-only
  blends and mismatched or non-contiguous sides stay same-length gap
  placeholders with typed warnings; strict still refuses them.
- Core tests (split into `otio_export/tests/transitions.rs` to stay under the
  line budget) cover both splits, odd-frame offset math, a dissolve on both
  ends of a middle clip and FadeBlack/continuity refusal; CLI
  `behaviour_export_otio` covers a strict export with a dissolve and titled
  + bare sequence markers.
- Resolve 21.0.2 smoke (2026-12-17, free, macOS 27 arm64): imported the
  strict export of a 30 fps red/green/blue sequence with a 15-frame odd
  dissolve and markers `Intro` (0.5 s) and bare (3.5 s). Resolve timeline
  `0..165`, Cross Dissolve frames `45..60` (offsets 7/8), clips `0..52`,
  `52..105`, `105..165`, markers at 15 and 105 (`Intro` and empty name).
  Resolve's API reports point markers as 1-frame durations and shows a bare
  marker as `Blue Marker` in `GetMarkers`; its OTIO export keeps the empty
  name and 1-frame range.
- Review follow-up (`nile-review` S01): inherited a maximum available range
  from a mapped tail dissolve so duration-less stills expose the outgoing
  side's post-roll handle (`dissolve_on_durationless_media_available_range_covers_handles`),
  and rejected a hand-built right side with negative pre-roll source
  (`dissolve_with_negative_right_preroll_stays_lossy`); corrected the
  `docs/cli.md` / `docs/pitfalls/otio.md` wording. The review also verified
  speed-adjacent dissolve math through the CLI.
- Verification: `PATH=/opt/homebrew/opt/ffmpeg-full/bin:$PATH
  CHECK_SKIP_INSTALL=1 ./scripts/check.sh` on the branch: 3972 passed, 0
  failed, 0 ignored (3187 default + 785 headless), plus fmt, clippy, line/
  complexity budgets, docs, parity and demo.
- Residual limits: FadeBlack/black-sided/edge/mismatched transitions and
  hand-built side spans outside their media remain lossy placeholders;
  `import-otio` remains cuts-only and still warns on `Transition.1` (not part
  of this export-mapping slice); non-sequence marker anchors remain lossy.
