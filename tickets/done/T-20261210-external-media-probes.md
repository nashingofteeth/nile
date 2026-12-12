kind: ticket
status: done          # proposed | active | blocked | review | done | dropped
area: analysis
branch: fix/external-media-probes               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Probe the media behind `verify`/`audit`

## Context
The crop-stability, duplicate, pumping and rendered-vs-source probes stay
external today. Decide each one: in-tree, or documented as external with the
reason.

## Acceptance
- [x] Each of the four probes has an owner line in
  `docs/pitfalls/analysis.md`: in-tree or external.
- [x] Any in-tree probe has a `hostile_*` or `behaviour_*` test.
- [x] No probe samples a keyed crop or a blend frame as if it were source.

## Outcome

Resolved all four probes; only crop stability is in-tree.

- **Crop stability — in-tree.** `crop-stable`
  (`crates/nle-core/src/expect/crop_stable.rs`) judges the authored crop pass
  plan (rate multiplied by the ease's peak, plus the dense per-frame sizes for
  `hold_size`), never the rendered pixels, so a keyed crop is never sampled as
  source. Added the end-to-end behaviour test
  `behaviour_annotation::annotation_check_crop_stable_reads_the_authored_plan`
  (a 40 %/s keyed pan fails a 25 %/s budget; the same key at 5 %/s passes after
  a re-export). Test commit `3047c2d4`.
- **Duplicate frames — external.** Owner `clipgen audit --rendered FILE`,
  fed by `nile frames --file`; per-frame pixel equality of the composite is a
  plan-quality signal used to re-plan, not a source product.
- **Pumping — external.** Owner `clipgen audit --rendered` (and `clipgen plan
  --frames`); luma sigma inside each shot comes from the rendered-frame rows,
  and the re-angle decision belongs to the planner.
- **Rendered vs source — external.** Owner `clipgen audit --rendered FILE
  --source FILE --source-start T`; the luma diff is a plan/pipeline check,
  while nile's source checks use the report map and typed products.

Owner lines live in `docs/pitfalls/analysis.md` ("Media probes
(`verify`/`audit`)"), and the clipgen port map no longer claims all four are
external. No probe samples a keyed crop or a blend frame as source, and no
runtime dependency was added.

Gates: focused test green; `CHECK_SKIP_INSTALL=1 scripts/check.sh --quick`
green (3415 passed, 0 failed, 0 ignored); `scripts/tickets.sh check`,
`scripts/docs-paths.sh` and `git diff --check` clean.

Residual: the three external probes are not exercised by nile; their contract
is the toolkit's, recorded here so a future in-tree port starts from the same
owner map.
