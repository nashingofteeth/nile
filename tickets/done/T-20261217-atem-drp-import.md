kind: ticket
status: done
area: atem
branch: feat/atem-drp-import
parent:
blocked-by:

# Accept ATEM switcher-state `.drp` files directly

## Context

Blackmagic ATEM live-edit `.drp` files (e.g.
`261123_Amaranth.drp`) are JSON-lines switcher-state logs with the same
sources/masterTimecode/mixEffectBlocks shape `nile import-atem` already parses;
they are not DaVinci Resolve project archives (real Resolve `.drp` projects
stay external through OTIO export). Today `import-atem` works on such a file
only if the caller knows to pass `--fps` (and its help still says `.jsonl`).
Make `.drp` a first-class input with frame rate inferred from the log's
`videoMode` header when no explicit/manifest/project rate exists.

## Acceptance

- [x] `nle-core::atem` exposes a pure video-mode parser for ATEM header
  strings: integer rates (`1080p24`, `1080p25`, `2160p50`) and NTSC rates
  (`1080i59.94`, `2160p29.97`, `23.98` → `24000/1001`) map to exact
  `Seconds`; malformed/unknown modes return `None`. Unit tests cover each.
- [x] `nile import-atem FILE.drp` resolves the frame rate in this order:
  explicit `--fps` → existing project fps on `--append` → manifest
  `timelineFps` → header `videoMode` → clear refusal naming `--fps` when
  none exist. Help/docs call the argument `The switcher log (.jsonl or
  .drp)`; `.drp` still uses the existing ATEM relative-media resolution,
  manifest auto-discovery, `--media`, `--map`, `--audio`, `--append`
  behavior. A binary Resolve `.drp` refuses with the OTIO handoff hint.
- [x] CLI `behaviour_atem` covers: `.drp`-named fixture with `videoMode` and no
  `--fps` imports at the inferred rate; explicit `--fps` overrides
  `videoMode`; missing `videoMode` and no other rate refuses clearly;
  `--append` keeps the project fps (ignoring a conflicting header mode).
- [x] A scratch import of the real `261123_Amaranth.drp` smoke-tests 24 fps
  inference, one session, ~150 cuts, resolved camera ISOs, and records the
  warnings/result in the Outcome.
- [x] Docs (`docs/pitfalls/atem.md`, `docs/cli.md`, `docs/clipgen-port.md`)
  distinguish ATEM switcher `.drp` logs from Resolve project `.drp` archives;
  parity help/path snapshots are refreshed for the CLI text change.

## Plan

- Add `videoMode` to the private ATEM `Record` (or a header scan helper) and
  `pub fn video_mode_fps(mode: &str) -> Option<Seconds>` in `atem.rs`; parse
  the suffix after the last `p`/`i` (e.g. `1080p24` → `24`, `59.94` →
  `60000/1001`) without floats in the model.
- In `import_atem_work`, read the log text before resolving fps; try
  `video_mode_fps_from_log(&text)` after the existing sources (explicit,
  append project, manifest, existing project) and before the refusal.
- Keep one parser path (`parse_log`) and one ATEM catalog verb; no duplicate
  `import-drp` command. Update `docs` and parity goldens via
  `scripts/parity.sh capture`.
- Rust concept: parse header metadata into a typed exact rate alongside the
  existing `Seconds` boundary, and keep resolution precedence in one
  expression so CLI/manifest/project/header rules cannot drift.

## Outcome

Landed on `feat/atem-drp-import` in `0efc02f7` (claim), `06436212`
(`.drp` acceptance + header `videoMode` inference, docs/parity, tests), plus
`7e495349` (S01 review fixes).

- `nle-core::atem::video_mode_fps` maps ATEM header modes such as `1080p24`,
  `2160p50`, `1080p29.97` and `1080i59.94` to exact `Seconds`
  (`23.976`/`23.98` → `24000/1001`, `29.97` → `30000/1001`, `59.94` →
  `60000/1001`); malformed entries are skipped so a later valid header can
  supply the rate.
- `import-atem` resolves fps in order: explicit `--fps` → append project
  rate → manifest `timelineFps` → header `videoMode` → clear refusal naming
  `--fps`. `.drp` is accepted as a switcher-log extension; real binary
  Resolve project `.drp` files are refused with the Resolve→OTIO
  `nile import-otio` handoff hint.
- Docs distinguish ATEM switcher `.drp` logs from genuine Resolve project
  archives (`docs/pitfalls/atem.md`, `docs/cli.md`, `docs/clipgen-port.md`);
  CLI help/parity snapshots refreshed (`--fps` default now names manifest /
  header `videoMode`).
- Real smoke: `nile --project <scratch>/nile.json import-atem
  /Volumes/LGM_VIDEO_3/261123_Amaranth/261123_Amaranth.drp` exited 0 with no
  `--fps`; inferred `24/1`, imported 1 session / 146 clips / 4 assets /
  4 camera groups, with warnings for `Black` and `Media Player 1` imported as
  gaps (program graphics/stills have no timeline clip model).
- Tests: core `atem` mode parsing (11 passed), CLI `behaviour_atem` 19 passed
  (`.drp` inference, explicit/append/manifest precedence, manifest fallback
  to header, missing-rate refusal, binary Resolve `.drp` hint).
- S01 review follow-up: stale `--fps` help fixed, malformed-header masking
  fixed, dead project-fps branch removed, manifest/header precedence tests
  added, binary `.drp` tailored refusal added, interlaced header-rate
  semantics documented (nominal field/rate written).
- Verification: `PATH=/opt/homebrew/opt/ffmpeg-full/bin:$PATH
  CHECK_SKIP_INSTALL=1 ./scripts/check.sh` on the branch: 4040 passed, 0
  failed, 0 ignored (3245 default + 795 headless), plus fmt, clippy, line/
  complexity budgets, docs, parity and demo.
- Residual limits: genuine Resolve project `.drp` parsing remains external
  via Resolve OTIO export; no multi-mic auto-discovery (one optional
  `--audio FILE`); interlaced ATEM logs were not available for a real smoke.
