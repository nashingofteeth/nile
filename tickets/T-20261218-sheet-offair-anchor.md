kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Anchor `nile sheet` for start times inside an off-air group gap

## Context

`nile sheet --asset 1 --start 1786.18 --end 1815.82 --cams 1,2,3 ...`
fails on the Amaranth ATEM project with:

```text
Error: --start is outside asset #1
```

Asset #1 is `261123_Amaranth CAM 1 01.mp4` (3444.7 s), and 1786.18 s is
inside the show. CAM 1 is a `CAM 1` media group whose parts are the on-air
windows; 1786.18 s is in a gap between two CAM 1 parts. `anchor_group_start`
(`crates/nle-cli/src/cmd/sheet.rs`) maps the anchor through
`group.media_time(asset, file)`, which only succeeds when the time is inside a
part, so it rejects an otherwise valid show-clock start. The same window works
with explicit `--cam 1=FILE` rows. During the 5-clip Amaranth clip-expert run
this blocked 4 of 8 contact sheets until every sheet was rebuilt with explicit
`--cam` rows.

The group parts all share one asset clock (`group_start - file_start`), just
like the clip expert's `angles::show_offset` fallback for candidates in an
off-air gap. A sheet start may legitimately sit in an off-air gap; it should
still anchor the session clock and let the other camera rows sample their
parts (and the anchor's own off-air cell stay black).

## Acceptance

- [ ] `nile sheet --asset 1 --start 1786.18 --end 1815.82 --cams 1,2,3` on
      the Amaranth project (or a unit fixture with a grouped camera and an
      off-air gap) succeeds and samples the same group-clock window as the
      equivalent explicit `--cam` rows.
- [ ] Unit test in `crates/nle-cli/src/cmd/sheet.rs` proves
      `anchor_group_start` maps a gap start through the shared
      `group_start - file_start` origin; disagreeing part origins still
      refuse rather than guessing; a start outside the asset's own bounds is
      still refused.
- [ ] Explicit `--cam CAM=FILE` rows and the existing in-part behavior are
      unchanged.

## Plan

Use the asset's shared part origin (`group_start - file_start`) when the start
falls in a gap and every part for that asset agrees on one origin; keep
`media_time` for starts inside a part or implement both through one origin
helper. Refuse when origins disagree or no asset part exists. Add the unit
case beside the existing `sheet.rs` tests and note the behavior in the
`nile sheet` docs if needed.

## Outcome
