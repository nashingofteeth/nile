# AGENTS.md

`nile`'s operating manual: the rules an agent needs before acting. Usage:
`README.md`; roadmap: `PLAN.md`; per-subsystem lore: `docs/`. The user is
**learning Rust** through this project (from JS/PHP): teach as you build —
see "Learning Rust along the way".

## Layout and where to read first

| Crate | Job |
|---|---|
| `crates/nle-core` | Pure timeline logic — time math, media metadata, EDL model, edit ops + undo history. No processes. |
| `crates/nle-ffmpeg` | ffprobe/ffmpeg wrappers, filter-graph compiler. |
| `crates/nle-protocol` | JSON-RPC 2.0 wire types + blocking client/server. Envelopes and typed calls only; no project I/O, process, or socket. |
| `crates/nle-expert-kit` | Shared expert manifest/capability check, protocol context, intent drafts, artifact/case stores. Experts are clients, never engines. |
| `crates/nle-cli` | The `nile` binary (plus an `nle` symlink alias) + TUI + mpv IPC client. |

| Before touching | Read |
|---|---|
| `edl.rs`, `import-edl` | `docs/pitfalls/edl.md` |
| `otio.rs`, `import-otio` | `docs/pitfalls/otio.md` |
| `detect.rs`, `detect-edits` | `docs/pitfalls/detect-edits.md` |
| `atem.rs`, `import-atem` | `docs/pitfalls/atem.md` |
| `graph/`, `preview/`, `proxy/`, mpv | `docs/pitfalls/mpv-ffmpeg.md` |
| actions, trims, playhead | `docs/pitfalls/playhead.md` |
| transitions, blends | `docs/pitfalls/transitions.md` |
| `nle-protocol`, `serve`, wire methods | `docs/pitfalls/protocol.md` |
| sequences, selection, `nile sequence` | `docs/pitfalls/sequences.md` |
| annotations, `nile annotation`, analysis (`nile analysis`); text, `nile text` | `docs/pitfalls/annotations.md`, `docs/pitfalls/text.md` |
| analysis sampling, cache/analysis | `docs/pitfalls/analysis.md` |
| render reports, `nile report`, export | `docs/pitfalls/render-report.md` |
| effect keyframes, keyed effects, crop | `docs/pitfalls/crop-keyframes.md` |
| experts, `expert.json`, kit, intents | `docs/experts.md`, `docs/pitfalls/intents.md` |
| worktrees, parallel agents; fast lane | `docs/worktrees.md`, `docs/fast-lane.md` |
| the borrow checker or clippy | `docs/rust-notes.md` |
| long audits, `/audit` | `docs/review-loop.md` |

Low-dependency stance: **the runtime set is frozen** — no runtime dep without
explicit justification (hand-rolled ~50 lines beats a tree), no external
network except the loopback preview stream. **`tui` is a default Cargo feature**: keep
`cargo build/test --no-default-features` green. ffmpeg/ffprobe/mpv are the
attack surface: no shell, `--` before positional paths, isolated mpv config
and IPC socket; `Cargo.toml`/`Cargo.lock`/`.cargo/config.toml` own deps,
profile and lld flags.

## Keeping the docs current

`README.md` = how to **use** it; `PLAN.md` = where it is **going** (it links
`tickets/`, the only backlog); `AGENTS.md` = the always-on rules; `docs/` = per-area notes read on demand.

**Agents may always update `PLAN.md`** — status rows, pending lists, the next
pointer, and a milestone landing's row/status/deferrals — without asking; keep
it accurate when a slice lands, but don't rewrite the roadmap unilaterally.
`AGENTS.md` changes need approval; `README.md` and `docs/` move with the code.

**Default is don't add.** A note earns a place only if it changes an agent's
default action and is not obvious from the code, a test, `README.md` or a
commit body.

Keep AGENTS rules ≤3 lines, imperative, with a file/symbol/test guard; fold
findings into the existing rule, subsystem detail into
`docs/pitfalls/<area>.md` (plus an index line), war stories into the commit
body. Prune at each milestone: delete what the code enforces first.

## Learning Rust along the way

**Every implementation step should teach, not just ship** — in plans,
explainers and commit-adjacent notes:

- Name the Rust concept and why; prefer the idiomatic construction and say what it replaces (illegal states unrepresentable, exhaustive `match`, decide/apply split).
- Call out the compiler/clippy gotcha; the running list is `docs/rust-notes.md`. Keep it tied to a real file/line.

## Working loop

One slice, one branch; each step is the default, skipping one needs the user to say so — except **fast lane** ("fast lane"/"fast-lane"/"quick local"): edit in `.worktrees/fast` on `fast`, run `scripts/fast.sh "msg"` (fmt/build/install/commit, `Fast-Lane: true`; no ticket/review/gate, never push), harden with `scripts/harden.sh` — `docs/fast-lane.md`.

1. **Plan first.** File or claim a `tickets/` item (`tickets/README.md`; a
   one-commit fix is exempt), settle scope, model/API, tests and docs before editing; no second roadmap. In Plan mode, edit nothing.
2. **Branch from `main` in a worktree.** `feat/<slice>` or `fix/<slice>` under
   `.worktrees/`; never work or commit on `main`; parallel subagents get one
   worktree each (own target, `CHECK_SKIP_INSTALL=1 scripts/check.sh`), removed
   after merge.
3. **Commit in reviewable slices.** Core/model, then front-ends and protocol,
   then tests/docs; one logical change per commit (`feat:`/`fix:`/`refactor:`/
   `docs:`), subject then a short why, naming the Rust concept and its test.
4. **Verify before the final commit.** Code: focused tests, then
   `scripts/check.sh` (full gate) before pushing. Markdown-only (`README.md`,
   `PLAN.md`, `AGENTS.md`, `tickets/**`, `docs/**`) skips it: `git diff --check`,
   `scripts/tickets.sh check`, touched paths/links, smoke-run changed examples;
   doc comments still need `cargo doc -D warnings`. Push with a clean tree.
5. **Review, then merge only on request.** Run `/review` (or `nile-review`) on
   the branch and fix findings there; a review is not merge permission, and the
   branch reviewed is the one that merges (no `fix/...-review`). To merge:
   `git merge --no-ff`, rerun `scripts/check.sh` on `main`, push, delete the
   branch locally and remotely, track CI and report the result, calling
   queue/runner failures infrastructure. "review" or "proceed" is not "merge".
6. **Plan next after merge.** Propose the next slice; keep `PLAN.md` current.

**Report each slice** with branch, commit range, exact totals, what was not done and the next decision; never claim an unobserved pass.

## Experts

- Experts are protocol clients: write only `experts/<name>/`, never `nile.json`/`.nile/` directly (nile-owned analysis state is written through the protocol), never spawn ffmpeg; nile never reads `expert.json` or runs them.
- Expert runs apply directly (post-review): propose/apply records Agent provenance, `--propose-only` stops before apply, and the human reviews/adjusts/leaves notes in the timeline afterward; approve/skip/reject stay local and never in MCP. Experts never render (nile previews/exports later). `nile-expert-kit` owns the manifest/capability check, run ledger, intent drafts and stores.

## Model invariants

- **Compatibility: none, by design.** `nile.json` and `.nile/project-<file>/` are
  local state: old files are **rejected** with a clear error, never misread —
  rebuild (`./demo.sh`; v25: `nile project migrate`); bump the version, no
  silent migration. Times are exact rationals (`"30000/1001"`); floats only at ffmpeg/IPC.
- **Frames are 0-based everywhere** (`f0` = first frame); a `dur` timeline
  spans `[0, dur)`, last at `dur - 1/fps`. Frame→seconds use
  `checked_frames_to_seconds` (typed refusal, never a panic).
- **Every write path clamps clips to their media.** `Document::save` clamps
  before writing, `History::apply` after every batch; new saves use `Document`.
- **Sequences.** Switch via `Document::select_sequence` (undo too);
  `Document::save` clamps every sequence — `docs/pitfalls/sequences.md`.
- **Track-scoped edits.** A track-resolving edit is `*_on(project, track, …)`; the
  plain name wraps the first video track; new ops take the index, not a fresh
  `video_track()`; a stale index returns `TrackNotFound` (`track_at`).
- **A track is a sequence.** A trim that shortens a clip without a gap op ripples
  the followers; gap trims always ripple; inward gap moves ripple, outward growth
  honours `e`/`E`. An append at/past the end is one gap (`append_at_end`);
  `e`/`E`, Normal `{`/`}` and Extend `[`/`]` agree on `GapHead`, no redundant variants.
  Floors are slivers: `insert_from_pool` floors to whole frames; zero-width is skipped.
- **The base video track is the master sequence.** A length-changing edit there
  shifts/removes the same span on every other synced track (`apply_synced`); a non-base
  track opts out with `track sync N off` (the master is clamped on). Overlay/audio
  edits stay local; a boundary skips with a notice.
- **Speed.** `Clip.speed` is a rational rate; timeline duration = source /
  speed. Cross only via `source_time`/`offset_of_source` (`source_at`/
  `timeline_offset_of`, checked `source_span`/`checked_source_span`); a speed change ripples and proxies any non-1× clip;
  CLI/TUI take a **percentage** (100 = normal), the model the rate (`@2×`).
- **Transitions.** Trimming beside or through a blend moves the blend, never a
  gap; a retime scales each side's span, not its rate; a blend is opaque,
  video-only, sides contiguous at one rate — full model:
  `docs/pitfalls/transitions.md`.
- **An edge trim addresses the segment on its side, never deletes a clip.**
  `i`/`I` the one ending at the playhead, `o`/`O` the one starting there; a
  clip's opposite edge clamps to one frame — `docs/pitfalls/playhead.md`.
- **Undo/history.** Writes through `History` (edits, assets, `edit_tracks`)
  record; whole-project rebuilds (`init`, `import-*`, `detect-edits`)
  re-baseline via `save_and_reset_history`, or undo refuses. `Change::Tracks`
  covers track add/mute/rm and sync ripples by exact equality; stacks persist.
- **State lives with the project.** `nile.json` and `.nile/project-<file>/`
  (`history.json`, `clipboard.json`, `analysis/`, `cache/`); `nile default FILE`
  sets `.nile/config.json`, `--project` overrides. No scattered state files.
- **Gaps and the pool.** `Mode::Pool(PoolState)` keeps "pool open" and its
  selection together; tracks are 1-based (0 refused); a shorter track pads
  with a trailing gap. `view.json` keys source marks by asset id;
  `remember_pool` saves the asset, clock and timeline; `open_pool` restores.
- **One quantizer per axis.** Draw from the same function the playhead/cut
  indicator uses (`Viewport::col` with the active viewport; `marker_col` is
  its unzoomed fit wrapper), or drawn edges drift from real cuts.

## Monitor and export

- The monitor plays the **composite**, not the active track: `composite_segments`
  picks the topmost material on every unmuted track (black only where all are
  gaps). Switching tracks does not reload it; `nile edl` prints it.
- **The active track drives navigation and edits, not the monitor.** Digits are
  vim counts, so selection is `t`/`T`/`<N>t` — bare `1..9` would break `3l`.
- **The monitor proxies whatever `edl://` can't express** (effects, non-1×,
  transitions, non-stretch fit, foreign sizes, audible mixes) via the export
  graph; cache `.nile/project-<file>/cache/proxy` (`docs/pitfalls/mpv-ffmpeg.md`).
- **A sequence's export preset is a setting.** `Document::set_export_preset`
  bumps revision/`manual_edits`, no undo; export/job fall back to its tier.
- **Export stays byte-identical for the simple case:** one video track + no
  audio track keeps the classic concat path; otherwise every track is padded
  to the timeline length, video layers `overlay` bottom→top (upper gaps
  `black@0.0`/`yuva420p`), audio `amix`es, muted tracks drop out. A video
  track plus audio takes the multi-track path (fast = no audio).
- **Jobs are server state.** `nile serve` owns `.nile/project-<file>/jobs/<id>/`
  (`job.json` + snapshot), renders under a CAS submit, never resumes `running`
  or replaces an output, `rm`s/prunes only terminal jobs, and sweeps a
  terminal record's hidden temp (`cargo test -p nile jobs`).

## CV checks

- **CV products are source products.** `subject-in-frame` maps each output
  frame through the report to `(clip, source)`, then the product grid and the
  resolved window (`Effect::resolved_stack`/`Effect::at` → `Effect::geometry`).
- **Blends are unverifiable.** Never sample a composite (`expect/`, `timeline/`);
  keyed crop/scale/offset resolve via `Effect::geometry`, `cover` via report canvas (`expect::tests`).

## Editing and TUI conventions

- **One action catalog, four front-ends.** Every timeline edit is an `Action`
  (`nle-core/src/action/mod.rs`) run by `run_action`; keys, `:cmd`, the CLI and
  serve use it, and `:cmd` *is* the CLI grammar (`--at`/`--track`/`--clip` default
  to playhead/active track/clip-under, except `:effect --at`, which keyframes a
  static effect). A new action = variant + one `action_table!` row (`slot => pattern => sample`, the wire sample) + matching `SPECS`/`Cmd` entries + both parity tests; the
  macro derives `slot`, `SLOTS` and `sample_actions()`. Session state is not
  an action; the catalog is the wire DTO, so no parallel action request type.
- **CLI, TUI, and serve share one session.** Load/edit/save go through
  `nle-cli/src/session/`; anchoring via `session/playhead.rs` — don't duplicate.
- **One interactive session per project.** A local TUI, `nile serve` and `nile mcp`
  share `serve.lock` (`session/lock.rs`); a second interactive session refuses,
  `--stdio --no-lock` for pipes/tests, remote/`--dump` skip; CLI writes keep the hand-off.
- **Range ops are catalog actions.** `DeleteRange`/`YankRange`/`PasteRange` back
  `d`/`y`/`p` via `run_action`, never `edit::delete_range_on`/
  `insert_segments_on`; `DeleteRange` extracts by default (restores the boundary
  blend's handle, drops interior ones), `--lift` replaces the span with a gap and
  rewrites no outside segment; `p` (`RangeRegister`) needs `:paste --range`.
- **Deleting a transition side removes the blend.** `dd` leaves the target's
  visible span as a gap, `D` ripples it away, and both restore the surviving
  side's borrowed handle; a gap beside a blend follows the ripple rule, and
  range deletes apply this at the boundary.
- **`--clip N` finds the clip's own track** (`resolve_track`); `--track`
  addresses positional targets only; tracks are 1-based (0 refused, `cli_index`).
- **The message line has one writer.** `run_action` sets the notice; a command
  that already set one returns `None` (`command_key`, `tui/tests/sync.rs`).
- **Case encodes ripple** (`e`/`E`, `i`/`I`, `o`/`O`) everywhere except visual
  range deletes (`d` extracts, `D` lifts). **`hints_for` is the single source of
  mode hints**; the panel shows only the latest notice; `:help` prints `COMMAND_HELP`.
- A key-capturing panel forwards valid actions; `M` toggles the pool; track
  changes retarget `enter` but keep the preview (`select_active_track`).
- **Import is yazi-first but optional.** `a` runs `yazi --chooser-file`,
  else `:import`; never shell out — it quotes paths and probes on a worker.
- **The timeline panel sizes to show every track** (`panel_heights_with_info`;
  `panel_heights` is the test wrapper): one row per track, two filmstrip rows
  per video track when on, waveform rows, marker and borders; keys/message drop first; an open fx form's fields outrank a track row and its hints drop before a field; hints ≲76 cols.

## Playhead

- Normal edits follow the **media frame** (clip id + source); extend lands on
  the edge; undo/redo restore pre-edit; deletes keep the offset (seam/gap).
- **A no-op edit must not move it**; an anchor survives while the segment
  does; each sequence keeps its own cursor; writes clamp to `last_frame`
  (`dur - 1/fps`), never `end`; track/pool changes leave it.

## Testing and debugging

- **Integration batteries back the unit tests.** `tests/behaviour_*.rs` assert
  *results*; `hostile_*` holds garbage to *invariants*; `fixtures.rs` pins the
  2-cam show. New behaviour → `behaviour_*`; garbage → `hostile_*`; fixture →
  `fixtures.rs`. `tests/common/fixtures/` shares media at
  `~/.cache/nile/fixtures-media` (templates per binary); bump `FIXTURE_REV` or
  delete the key if stale.
- **Split decide from apply** so logic is testable without mpv/ffmpeg:
  `plan_for_armed`/`apply_extend_plan`, `commit_batch`/`run_commit_action`,
  `pool_step_target`/`pool_step`, `edit_anchor`/`reanchor_playhead`.
- **TUI render tests** use `ratatui::backend::TestBackend`, read the `Buffer`
  cell by cell (count the border) and print the grid before assertions.
- **Beware tests that pass by coincidence.** A one-item fixture where id ==
  index hides an id-vs-index bug; build the distinguishing case (two assets).
- **The monitor is behind the `Mpv` trait**; TUI routing is tested with
  `FakeMpv` (add a `Call` variant, assert on it).
