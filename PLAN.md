# nile — plan of record

Project and command: **nile**. Status: **M6 shipped; the expert foundation,
the clipgen port and the keyed-crop renderer are merged.** The landed
milestone history is in `docs/history.md`; this file is the forward roadmap.
**Model versions:** Project v38/history v41. Project files are v38 (v38, or
the build refuses); sidecar v41 (history v41). The schema pair
(project v38 / history v41) is recorded in `docs/history.md`.

**Next up:** the 2026-12-22 audit ledger (S00–S21), the 2026-12-23 verifiable edit loop plan (`T-20261217-verifiable-edit-loop`), the 2026-12-30 audit ledger (89 findings, nine remediation slices) and the fresh 2026-12-31 audit ledger (85 findings, 13 fix slices plus CI follow-ups) are closed with 0 open findings and green CI on `026bbc95`; Stages 0–4 (`T-20261223-verifiable-evidence-bundle`, `T-20261223-verifiable-review-queue`, `T-20261223-verifiable-perception-catalog`, `T-20261223-verifiable-flagship-certification`, `T-20261223-verifiable-benchmark-mcp`) landed evidence bundles, the TUI review queue, bounded look/listen + expectation catalog, clip certification and the public 2-cam benchmark + read-only `nile-mcp` bridge. Framing, selection tightening and judge sheet policy landed; the 2026-12-25 structure audit remediation (`T-20261225-structure-audit-remediation`) split stores into `nle-store`, made the MCP split explicit, pinned macOS CI, split hotspots and fixed fixture/benchmark defaults; text-based transcript editing (`T-20261210-text-based-editing`) and visual select-mode mouse drag (`T-20261210-select-mode-drag`) landed; linked A/V and multi-cam pairs (`T-20261213-linked-av-pairs`) landed in project v34/history v37; mattes (`T-20261210-mattes`) landed in project v35/history v38; image/bitmap mattes (`T-20261227-image-matte`) landed in project v36/history v39; matte coverage in CV checks (`T-20261227-matte-cv-coverage`) landed with tracked ellipse masks, keyed matte checks and unverifiable image mattes. Linked transitions/blends (`T-20261227-linked-transitions`) landed with link-mapped add/edit across video members, audio gap compensation, linked effect fanout and blend-aware delete/range restoration. Linked gap-layout trims (`T-20261227-linked-gap-trims`) landed with per-member gap preflight, common snapped edge trims and mismatch refusal; image-matte channel/invert options (`T-20261227-image-matte-options`) landed in project v37/history v40. Linked speed audio-gap reconciliation (`T-20261227-linked-speed-gap`) landed with transition-duration-derived audio trims, gap deltas and reclaimed-neighbour repair. Right-only linked audio transition gap alignment (`T-20261227-linked-right-audio-gap`) landed with clip-left seams reusing a covering gap so the right clip stays on the video seam (missing/short gaps refuse), black-left fades growing the gap, and speed/retime keeping trims and gaps aligned. Unlinked-clip speed beside a linked transition (`T-20261227-unlinked-speed-linked-transition`) landed with linked audio trims/gaps reconciled for unlinked left/right clip retimes, right-only gaps following the transition end, and mismatched/peer layouts refusing. Multi-cam unlinked speed (`T-20261228-unlinked-multicam-speed`) landed with linked video peer transitions retimed to the addressed span while linked audio reconciles. Blend far-edge insert hardening (`T-20261228-blend-edge-insert`) landed with trailing clip-to-black fade inserts re-anchoring the b side to the clip pre-roll (typed refusal without pre-roll, owned fade refusal) instead of hitting invariant panics; nested sequences (`T-20261210-nested-sequences`) landed in project v38/history v41 with representability, validation, children-first clamping, edit/undo, typed render/export refusal and OTIO deliberate warnings.
`T-20261213-full-fade-clip-identity` landed in project v32/history v35: a consumed clip's id stays on the full-fade transition side as `owner`, so effects, annotations and `dd` keep addressing it.
The text tool,
keyed-effect stack, clip-expert canvas-space reframe, preview stream,
static/linear audio normalization, `nile project migrate` and the macOS Rex
monitor pane are complete: every effect kind carries optional keyframes/origin,
crop composes as a canvas-space stack effect with fit-aware placement in clip
plans, and the checks resolve keyed stacks and cover fits per frame. Details
under “Open / deferred”.

The fresh 16-slice audit remediation landed as `T-20261211-audit-remediation-2`
(merged `504be4c8`), with the sequence-aware visual-cache follow-ups in
`T-20261211-visual-cache-followups` (merged `2ed13e74`). Its deferred fx-form
policy was settled in `T-20261214-closeout-exfat-fx`: the open form wins, its
fields outrank a track row, and its hints drop before a field.

**Code reduction:** `T-20261212-code-reduction-parity` filed six
parity-locked slices. T1 (`T-20261212-code-parity-harness`, merged
`ba928aaa`) froze the recursive CLI help, `:cmd` help and wire catalog, and
re-measured the baseline (56,656 production / 68,403 test lines in
`crates/`). T2 (`T-20261212-test-support`, merged `42925552`) and its
expert/scaffold follow-up (`T-20261212-scaffold-fixtures`, merged `6ab0bbda`)
centralized the probe/project fixtures for **−677 lines** from the T2 base.
T3 (`T-20261212-api-surface`, merged `e44d3932`) retired the test-only
session/monitor surface and trimmed the root facade: production **−28** lines
(57,395 → 57,367), `allow(dead_code)` down to four attributes, 44 uncalled
re-exports gone. T4 (`T-20261212-cli-cmd-schema`, merged `51d48612`) deleted
the 440-line `to_action`: the CLI now runs catalog verbs through the shared
`:cmd` parser after clap, production **−403** lines (57,367 → 56,964). T5's
ceiling test measured 114 wrapper lines, short of the ≥100 saving, so it is
dropped; T6 (`T-20261212-complexity-ratchet`, merged `b321b225`) added the
function/pub/dead-code ratchet. **The plan is closed.** The child slices
removed 1,108 lines in their own bases (677 + 28 + 403); the final tree at
T6's close measured 56,964 production / 68,363 test lines against T1's
56,656 / 68,403 (later tickets and audit fixes grew it; `scripts/measure-code.sh`
reports current counts). The −3% tree target was therefore not met; per the plan's kill criteria it closes
here instead of inventing slices, and T6 freezes the shapes that remain.

**Recent landings and backlog:** the near-term trio landed — `T-20261210-intent-assemble-cas`
(batch `assemble` CAS naming), `T-20261210-clipgen-cv-rows` (`luma3`/`vivid`/
`subject`, `--crop-analysis`) and `T-20261210-dual-apply-undo` (one history
entry per aspect). The docs/CLI guard (`T-20261212-docs-cli-parity`) also
landed, and the history v30 cleanup removed the unused
`TrackChange.start_frame`. The per-track sync opt-out landed as project v27
(`T-20261210-track-sync-lock`).
The 2026-12-12 parallel batch landed
`T-20261212-derive-preset-pin`, `T-20261210-external-media-probes`,
`T-20261210-transcribe-ranges` and `T-20261210-vertical-reframe`; their
Outcomes are in `tickets/done/`. The timeline NLE alignment
(`T-20261212-timeline-nle-alignment`) added unsnapped targeting, the one-frame
trim clamp, transition/paste sync fixes, full-clip fades, blend-aware retimes
and range Lift. Its residual cleanups: the structural `track_shift` plan
(`T-20261213-track-shift-plan`, landed), the full-fade span's clip identity
(`T-20261213-full-fade-clip-identity`, landed) and linked A/V pairs
(`T-20261213-linked-av-pairs`, landed). The agentic protocol hardening
(`T-20261213-agentic-protocol-hardening`) landed on protocol v6: the stdio
lock, stale-writer CAS, structured apply/error kinds, and `hello`
ownership/poison state. Open backlog in `tickets/` (`scripts/tickets.sh list`):
nested sequences, GPU offload, GUI, two merge tickets and standards rationale
owners; the
verifiable edit loop is the direction plan. Tickets hold detail; course
`init`/`transcribe` are inputs, `--no-steps` is `steps-run`, not expert gaps;
ingest/EDL/OTIO and rendering are engine features.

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
| Crates | `nle-core` (pure model) · `nle-store` (durable stores/sidecars, filesystem I/O) · `nle-ffmpeg` (wrappers + graph compiler) · `nle-protocol` (JSON-RPC wire types + blocking client/server, serde only) · `nle-expert-kit` (expert manifest/capability check, intent drafts, stores) · `nile` package (binary `nile` + an `nle` symlink alias + TUI + mpv IPC) |
| Project file | `nile.json` (v38, or `.nile/config.json` default) — media pool (embedded ffprobe reports), **media groups**, **annotations**, and **one or more sequences**, each with segment tracks. Exact rational times, atomic saves, validated on load; vim is a legitimate UI for it |
| Preview | mpv `edl://` — instant cuts, EDL time = timeline time. Gaps → cached 10 s black file. Effects, speed changes and transitions → cached proxy renders |
| Export | filter-graph compiler: `trim`/`atrim` + normalization + `concat`; gaps → `color`/`anullsrc`; frame-grid snapping; hw tail; `-/filter_complex` script files |
| Encoders | `cpu` (libx264), `vaapi` (Linux/UHD 630), `qsv` (Quick Sync), `videotoolbox` (macOS), `x265` (HEVC, `max` tier), `svt-av1` |
| Time | `Rational64` everywhere; floats only at ffmpeg/IPC boundaries |
| Undo | per-sequence frame-topology history (segment before/after), provenance, sidecar v41 (grouped batches, media groups, annotations, timeline anchors, effect keyframes/origins, sequence audio post, subject checks, full-fade owners, adjustment layers, link ids, mattes, image mattes) |

**Lessons banked in comments:** `-filter_complex_script` removed in ffmpeg
9 → `-/filter_complex`; filter options use `:` not `,`;
`-avoid_negative_ts make_zero`; mpv EDL's 3rd field is **length** not end;
mpv blocks `lavfi://` inside EDL (hence black-file cache).

### Model decisions (settled)
- **Segment model:** a track is a sequence of `Segment = Clip{..} | Gap(dur)`;
  clip start is a prefix sum; overlaps unrepresentable; trailing gap ordinary.
- **No silent compatibility** (detail in AGENTS.md): a format bump rejects
  old files and nothing migrates automatically. `nile project migrate` is the
  explicit one-way rewrite for v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 files to v38 (and backs
  up/resets a pre-v41 history sidecar); rebuilding via `./demo.sh` remains the
  fallback for other bumps.
- **Media pool** shared by id: `add_asset` / `asset_usage` / guarded `remove_asset`.
- **Id allocation** is checked: allocators issue ids from 1, never assign
  `u32::MAX`, and their last assignable id is `u32::MAX - 1`.
  `Project::validate` refuses any id at `u32::MAX`, and allocators — including
  the CLI import/detect counters and `add_asset` — return
  `ProjectError::IdExhausted` once `u32::MAX - 1` is in use. Clip and
  transition ids are also unique across every track of a sequence
  (`ProjectError::SegmentDuplicate`), because `next_clip_id` and `--clip`
  address one sequence-wide space.
- **Playhead anchoring:** normal edits follow the *media frame*; TUI armed
  extend commits land on the *edge* while serve/one-shot Extend anchors by the
  shared media frame; undo restores the *pre-edit* position; delete lands at
  the seam (ripple) or the same offset in the resulting gap (plain).
- **Frames are 0-based** everywhere (`f…`, timecode `:FF`).

## Keymap

Canonical keymap lives in **README.md** (the user manual); keep it there
and update it in place. Summary only, for orientation: transport/motion
(`space`, `h/l/H/L`, `f/F`, `j/k`, `w/b`, `n/N`, `gg/G/0/$`, `< >`, counts),
editing (`i/o`, `I/O`, `s`, `_`, `dd/D`, `yy/p/P`, `u`), and extend
(`e/E`, `[ ]`, `< >`).

## Open / deferred

- **Open backlog:** nested sequences, GPU offload, GUI and two merge tickets; standards rationale owners; all in `tickets/`. The verifiable edit loop (`T-20261217-verifiable-edit-loop`) is closed: certification reports (`nile.expert-certification/1`, `clipgen inspect`/`certify`), `scripts/benchmark.py` and read-only `nile-mcp` live in kit/experts/scripts; nile never reads manifests or runs experts.
- The gate guard covers a live `nile serve` (and any TUI attached to it) via
  `serve.lock`; a standalone local TUI now takes the same lock, so it is
  detected too (a remote TUI still uses its server's lock).
- **Preview stream (landed):** Play streams 720p MPEG-TS over loopback TCP
  from the playhead, muxes AAC, and pause/seek cancels straight back to the
  cached EDL. A stream window is 60 s; press Play again for a fresh one.
  Sequential proxy-window builds on the monitor worker remain the fallback when
  the stream cannot start, and the windowed cache keeps scrubbing/replay instant.
- **Monitor pane (landed):** `nile edit --monitor-pane` puts mpv in a Rex split
  above the TUI with `--vo=kitty`; without the flag the monitor stays the
  separate window. The image is pinned to the pane's pixel box and terminal
  mouse reporting is off. nile keeps the IPC socket and command loop.
- **Audio normalize (landed):** `LOUDNORM_FILTER`
  (`loudnorm=I=-16:TP=-1.5:LRA=11`, `graph/filter.rs`) runs with
  `linear=true`: the gain stays static when the programme can reach the target
  inside the peak ceiling, and dynamic gain is only the fallback for genuinely
  variable levels. `nile export --gain-db DB` is the explicit static path (one
  `volume` plus `alimiter=limit=0.7:level=false`) and warns above ~18 dB.
- **Migration (landed):** `nile project migrate` converts v25 point markers
  from `Anchor::Timeline` to `Anchor::Sequence` (v26 adds the sync default)
  and backs up/resets a pre-v41 history sidecar; the version error names the
  command and backup path. There is still no silent migration, by design.
- **Audit remediation:** batches one through nine from the durable ledger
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
  AGENTS quantizer/speed/catalog wording are merged. A second sweep (the
  61-finding ledger) landed in batches A–E: A — checked OTIO/report arithmetic,
  history-sidecar refusal and safe migrate writes; B — the ripple-delete seam,
  paste over a blend and extend-plan timeline seconds; C — proxies carry plain
  audio, tracks-only audibility and black-cache naming; D — visual count
  consumption, crop-form rows, serve panic cleanup, the atomic session lock and
  the fixed sink's `--`; E — the documentation drift (F00/F01/F02/F04/F07/F09/
  F12/F14). The 2026-12-22 audit ledger (S00–S21) is closed with 0 open
  findings after all remediation slices merged; the only environment gap is
  the local gate's missing `shellcheck` (CI runs it), and each fix retains its
  repro guard against the current tree. The 2026-12-30 ledger's first slice (`T-20261230-audit-keyed-rationals`) landed checked keyed-effect retime/scale/origin arithmetic (origin bound included), `split_left_at`/proxy source checks and typed refusals through core edits, previews and OTIO baking; the next slice (`T-20261230-audit-load-invariants`) refuses invariant-violating projects and duplicate effect kinds on load/save and fails duplicate-crop expectation checks. `T-20261230-audit-boundary-guards` scans dependency allowlists relative to the workspace root and restricts internal crate dependencies per crate directory and actual package identity. `T-20261230-audit-edit-transition-edges` applies exact trim edges and reconciles/refuses grow and sync-splice boundaries around blends. `T-20261230-audit-persistence-undo` resets sidecars before saves, rolls back paired raw writes, preserves deferred annotation validation and classifies `sequence.audio` save failures. `T-20261230-audit-render-media` guards matte/detect paths, previews audio-only material and overlapping blends, bumps `RENDER_VERSION`, emits exact static crop filters and reports opaque text cards distinctly. `T-20261230-audit-interchange` keeps raw/decoded OTIO clip spellings distinct, maps ATEM sources without `_index_` by list position, refuses invalid OTIO available start rates, marks track sync/clip links as typed OTIO lossy features, stops EDL matching at an ambiguous exact tier, and pairs `detect-edits --track` with `--append`. `T-20261230-audit-ui-serve-jobs` makes CLI one-shot actions follow the media frame/seam, fixes the TUI idle playhead flush, bounds socket write backpressure, inserts gaps/pastes before text starts and refuses a base edit when a synced follower text would be split, fixes direct-applied approval labels, restricts run-ledger mutation, budgets terminal job write failures, and retries next queued jobs. `T-20261230-audit-docs-guards` corrects README/PLAN/pitfall/history/expert drift, cites real guard files, runs grammar/actions parity, scans every `run_ffmpeg*` caller argv, and adds hostile edge and maintenance-contract coverage.
- Old fixture-cache keys are never pruned (only `*.tmp-*` debris); `cargo
  clean` is the escape hatch.
- `AGENTS.md` is capped at 131 lines by `scripts/line-budget.txt`; `docs/standards.toml` + `scripts/standards.sh`/`doc-budget.sh` guard rules and docs ceilings; standards plan `T-20261217-standards-as-checks` closed after Slices 0–4, agent feedback, boundary/invariant follow-ups and a rationale audit (434 rules: 408 enforced, 0 enforceable, 0 code-shape, 26 rationale); ongoing rationale owners are `T-20261217-standards-manual-rationale` (8) and `T-20261217-standards-rationale-maintenance` (18).

## Open decisions (non-blocking)

1. M7 GUI technology (`T-20261214-gui`).
