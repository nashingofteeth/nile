# nile — plan of record

Project and command: **nile**. Status: **M6 shipped; the expert foundation,
the clipgen port and the keyed-crop renderer are merged.** The landed
milestone history is in `docs/history.md`; this file is the forward roadmap.
**Model versions:** Project v26/history v29. Project files are v26 (v26, or
the build refuses); sidecar v29 (history v29). The schema pair
(project v26 / history v29) is recorded in `docs/history.md`.

**Next up:** the preview FIFO/MPEG-TS stream (720p, seek cancels to the
cached EDL), two-pass/static audio normalization and a playable migration
path for old project/history anchors. A macOS/Rex monitor-pane path
(`nile edit --monitor-pane`, mpv `--vo=kitty`) is in flight. Details under
“Open / deferred”.

**Remaining:** the local Ollama transport; batch `assemble` is
blocked by the intent base-revision CAS (deliver, re-propose, re-approve);
vertical reframing is not ported (the crop stays full-height); the media
probes behind `verify`/`audit` (crop stability, duplicates, pumping,
rendered-vs-source) stay external; transcribe still needs
`--audio-group`, CLI `--ranges` and a serve/job variant; `clipgen cv` still
needs richer `luma3`/`vivid`/`subject` rows and `--crop-analysis`; a dual
apply still needs one undo per aspect; real-media parity harnesses are
opt-in; course `init`/`transcribe` are inputs and `--no-steps` is structural
(the step pass is `steps-run`).
Ingest/EDL/OTIO and rendering are engine features, not expert gaps.

The README is the user-facing how-to; `AGENTS.md` carries the operating rules;
`docs/` holds the per-area notes. Keep this file in sync as milestones land.

## Vision

A terminal-native NLE: **TUI dashboard + mpv monitor window, vim
keybinds, FFmpeg underneath.** A general-purpose NLE built to be **high
performance with low system requirements**: the Rust process stays small and
responsive (8 GB RAM and 8 threads are plenty) while decode/encode is
delegated to ffmpeg/mpv, using hardware paths when available. Rust, learned
along the way with JS/PHP→Rust explainers per milestone.

**Rejected alternatives:** ffplay as monitor (no IPC), linking libav
(spawn the binary instead), building on MLT, async/tokio (threads
suffice).

## Architecture

```
nile (process)                       mpv window (child) or Rex pane (kitty VO)
├── engine lib (EDL, undo, cache)   ├── hw decode (VAAPI / VideoToolbox)
├── TUI (ratatui) ◄─ JSON IPC ─►    ├── edl:// instant preview
└── spawns ffmpeg (export/preview)  └── observed time-pos → playhead
```

| Piece | Decision |
|---|---|
| Crates | `nle-core` (pure model) · `nle-ffmpeg` (wrappers + graph compiler) · `nle-protocol` (JSON-RPC wire types + blocking client/server, serde only) · `nile` package (binary `nile` + an `nle` symlink alias + TUI + mpv IPC) |
| Project file | `nile.json` (v26, or `.nile/config.json` default) — media pool (embedded ffprobe reports), **media groups**, **annotations**, and **one or more sequences**, each with segment tracks. Exact rational times, atomic saves, validated on load; vim is a legitimate UI for it |
| Preview | mpv `edl://` — instant cuts, EDL time = timeline time. Gaps → cached 10 s black file. Effects, speed changes and transitions → cached proxy renders |
| Export | filter-graph compiler: `trim`/`atrim` + normalization + `concat`; gaps → `color`/`anullsrc`; frame-grid snapping; hw tail; `-/filter_complex` script files |
| Encoders | `cpu` (libx264), `vaapi` (Linux/UHD 630), `qsv` (Quick Sync), `videotoolbox` (macOS), `x265` (HEVC, `max` tier), `svt-av1` |
| Time | `Rational64` everywhere; floats only at ffmpeg/IPC boundaries |
| Undo | per-sequence frame-topology history (segment before/after), provenance, sidecar v29 (grouped batches, media groups, annotations, timeline anchors, crop windows, crop keyframes, sequence audio post, subject checks) |

**Lessons banked in comments:** `-filter_complex_script` removed in ffmpeg
9 → `-/filter_complex`; filter options use `:` not `,`;
`-avoid_negative_ts make_zero`; mpv EDL's 3rd field is **length** not end;
mpv blocks `lavfi://` inside EDL (hence black-file cache).

### Model decisions (settled)
- **Segment model:** a track is a sequence of `Segment = Clip{..} | Gap(dur)`;
  clip start is a prefix sum; overlaps unrepresentable; trailing gap ordinary.
- **No silent compatibility** (detail in AGENTS.md): a format bump rejects
  old files and there is no automatic migration. An explicit one-way
  `nile project migrate` may rewrite project/history anchors in place;
  rebuilding via `./demo.sh` remains the fallback until that ships.
- **Media pool** shared by id: `add_asset` / `asset_usage` / guarded `remove_asset`.
- **Id allocation** is checked: allocators issue ids from 1, never assign
  `u32::MAX`, and their last assignable id is `u32::MAX - 1`.
  `Project::validate` refuses any id at `u32::MAX`, and allocators — including
  the CLI import/detect counters and `add_asset` — return
  `ProjectError::IdExhausted` once `u32::MAX - 1` is in use. Clip and
  transition ids are also unique across every track of a sequence
  (`ProjectError::SegmentDuplicate`), because `next_clip_id` and `--clip`
  address one sequence-wide space.
- **Playhead anchoring:** normal edits follow the *media frame*; extend
  commits land on the *edge*; undo restores the *pre-edit* position; delete
  lands at the seam (ripple) or the same offset in the resulting gap (plain).
- **Frames are 0-based** everywhere (`f…`, timecode `:FF`).

## Keymap

Canonical keymap lives in **README.md** (the user manual); keep it there
and update it in place. Summary only, for orientation: transport/motion
(`space`, `h/l/H/L`, `f/F`, `j/k`, `w/b`, `n/N`, `gg/G/0/$`, `< >`, counts),
editing (`i/o`, `I/O`, `s`, `_`, `dd/D`, `yy/p/P`, `u`), and extend
(`e/E`, `[ ]`, `< >`).

## Open / deferred

- M7 GUI.
- The gate guard covers a live `nile serve` (and any TUI attached to it) via
  `serve.lock`; a standalone local TUI now takes the same lock, so it is
  detected too (a remote TUI still uses its server's lock).
- **Preview stream (next):** add a FIFO/MPEG-TS path to mpv for playback, at
  720p, instead of waiting for a proxy file to close. Stream only while
  playing; any seek/pause cancels the stream and loads the cached EDL at the
  target immediately, so seeking stays instant. Keep the windowed cache for
  scrubbing/replay, and keep the bounded 1 s focus chunk as the fallback when
  no cache exists. Audio can ride the TS stream; the continuous master stays
  optional.
- **Windowed preview follow-ups:** build cancellation on seek (a seek into an
  unready window shows black until `Done`); the final Ready and `Done` can
  both load when the playhead sits in the last window. Parallel proxy windows
  (2–4 workers) remain the fallback if the FIFO path is unavailable.
- **Monitor pane (landed on the branch):** `nile edit --monitor-pane` puts mpv
  in a Rex split above the TUI with `--vo=kitty`; without the flag the monitor
  stays the separate window. The image is pinned to the pane's pixel box and
  terminal mouse reporting is off. nile keeps the IPC socket and command loop.
- **Audio normalize (bug):** `LOUDNORM_FILTER` is single-pass
  (`loudnorm=I=-16:TP=-1.5:LRA=11`, `graph/filter.rs`), so quiet speech gets
  dynamic gain pumping (repro: 45 s, −41 LUFS, peaks −25 dBFS). Make
  `sequence audio --normalize` two-pass or static: measure integrated
  loudness/true peak, then one static `volume` plus a true-peak limiter
  (`alimiter=limit=0.7:level=false`). Add an explicit `--gain-db`/volume
  effect, warn when the required gain exceeds ~18 dB, and keep the dynamic
  loudnorm as an opt-in mode for programmes with genuinely variable levels.
- **Migration gap (v25→v26 anchors, v28→v29 history):** point markers moved
  from `Anchor::Timeline` to `Anchor::Sequence`, so a v25 project needs 15
  hand conversions, and the v28 undo sidecar is incompatible (backed up and
  reset). Add `nile project migrate` (project + history) or a documented
  conversion command; at minimum the version error should print the exact
  steps and the backup path instead of only “version not supported”.
- **Audit remediation:** batches one through eight from the durable ledger
  (`~/.local/state/nile/review/`) are merged: batch one — F02.1 state key,
  F04.1 no-op effects, F06.1 time parse, F12.1 gap anchor, F15.1 planner
  rate, plus the long-name/live-session and extreme-fps follow-ups; batch two
  — version-first load, rate-less clamp, ffmpeg input paths
  (`local_path_arg`/`_os`, real schemes untouched), duplicate asset ids and
  annotation negative timecodes; batch three — probe/import register
  re-stamping, job-snapshot validate/clamp, blend-fit extend, checked speed
  arithmetic and effect-command stray flags; batch four — serve client
  deadlines, owner-only state dir and protocol docs; batch five — TUI hint
  width, dropped sheets and one key source; batch six — save mode,
  clamp-repair history, both-sides blend delete, checked source span and an
  exact classic graph; batch seven — gap-identity playhead anchors, no-op,
  audio-master and dump guards; batch eight — alternative flag parity,
  sub-frame video, id collision, empty project and planner snap; batch nine
  — one action table drives slot/SLOTS/sample and clap flags are pinned per
  verb with bool cross-parse. The documentation-drift sweep and the approved
  AGENTS quantizer/speed/catalog wording are merged. The remaining ledger is
  F00.1's environment gap (the local gate warns when `shellcheck` is absent;
  the scripts were verified with 0.12 and its SC2337 warnings fixed) and the
  documented hostile/identity limits; each fix must re-verify its repro
  against the current tree before it is trusted.
- Old fixture-cache keys are never pruned (only `*.tmp-*` debris); `cargo
  clean` is the escape hatch.
- `AGENTS.md` is at 250 lines against its 250 budget; keep it there.
- `TrackChange.start_frame` is serialized but unused; a candidate for a later
  protocol/state cleanup.

## Open decisions (non-blocking)

1. M7 GUI technology.
2. Per-track sync lock: let an overlay/audio track opt in or out of the base
   track's ripple. Current rule: the first video track is always the master.
