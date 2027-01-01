# AGENTS.md

`nile`'s operating manual: rules before acting. Usage: `README.md`; roadmap: `PLAN.md`; lore: `docs/`. The user is
**learning Rust** (from JS/PHP): teach as you build. Exact rules, tickets and guards live in `docs/standards.toml`; a
standard not listed there is not a standard.

## Layout and where to read first

`crates/nle-core`: pure model/edit logic (time math, metadata, EDL, edit ops + undo; no filesystem/process/network I/O). `crates/nle-store`: durable stores and sidecars (`.nile/...`, project/report sidecars).
`crates/nle-ffmpeg`: ffprobe/ffmpeg wrappers and filter-graph compiler. `crates/nle-protocol`: JSON-RPC 2.0 wire types
and blocking client/server (envelopes and typed calls only; no project I/O, process or socket). `crates/nle-expert-kit`:
shared expert manifest/capability check, protocol context, intent drafts, artifact/case stores (experts are clients,
never engines). `crates/nle-cli`: the `nile` binary, `nle` symlink alias, TUI and mpv IPC client.
`scripts/standards-boundaries.sh` guards crate purity, expert/nile boundaries, frozen deps and ffmpeg/mpv argv.

Read the matching area note before touching it:
`docs/pitfalls/{edl,otio,detect-edits,atem,mpv-ffmpeg,playhead,transitions,protocol,sequences,annotations,text,analysis,render-report,crop-keyframes,intents}.md`,
`docs/experts.md`, `docs/experts/`, `docs/worktrees.md`, `docs/fast-lane.md`, `docs/rust-notes.md`,
`docs/review-loop.md`. Registry prefixes are stable ids.

## Keeping the docs current

`README.md` = usage; `PLAN.md` = roadmap (`tickets/` is the backlog); `AGENTS.md` = always-on rules; `docs/` = per-area
notes. `scripts/standards.sh` checks the registry; `./scripts/standards.sh --report` lists open/ticketed rules. Owners
may always update `PLAN.md` status rows, pending lists, next pointer and deferrals without asking; keep it accurate when
a slice lands, don't rewrite the roadmap. `AGENTS.md` changes need approval; docs move with code. Default is don't add: a note earns a place only if it changes a default action and isn't obvious from code/tests/README/commit.

**New standards need a guard.** A new standard does not land without a test/guard in the same commit, or a
`docs/standards.toml` entry with an open ticket; update the registry and its doc pointer together. Keep AGENTS rules ≤3 lines, imperative, with a file/symbol/test guard; fold war stories into commit bodies and prune prose the code enforces.

## Learning Rust along the way

Name the Rust concept and what it replaces (illegal states unrepresentable, exhaustive `match`, decide/apply split), and
log compiler/clippy gotchas in `docs/rust-notes.md` tied to a real file. Examples: boundary newtypes (`TrackNo`, `SegmentId`, `SpeedPercent`, `SequenceCursor`), `Project::invariants`, and the parameter-struct clippy note.


## Working loop

One slice, one branch; skipping a step needs the user to say so — except **fast lane** ("fast lane"/"fast-lane"/"quick local"): edit in `.worktrees/fast` on `fast`, run `scripts/fast.sh "msg"` (fmt/build/install/commit, `Fast-Lane: true`;
no ticket/review/gate, never push), harden with `scripts/harden.sh` — `docs/fast-lane.md`.

**Plan first** (file/claim a `tickets/` item unless one-commit fix; settle scope/model/API/tests/docs; edit nothing in
Plan mode). **Branch from `main`** in a worktree as `feat/<slice>` or `fix/<slice>`; only `tickets/` paths may commit on `main` (nothing else),
one worktree per parallel agent (own target; `CHECK_SKIP_INSTALL=1 scripts/check.sh`). **Commit in reviewable slices**
(core/model, front-ends/protocol, tests/docs): one logical change per commit with subject, why, Rust concept and test.
**Verify before final commit:** focused tests then full `scripts/check.sh`; markdown-only skips the gate for
`git diff --check`, `scripts/tickets.sh check`, touched paths/links and smoke-run changed examples; `cargo doc -D
warnings` still applies; push with a clean tree. **Review, then merge only on request:** run `nile-review` on the branch
and fix findings before merging; the branch reviewed is the one that merges (no `fix/...-review`); merge `--no-ff`,
rerun gate on `main`, push, delete local/remote branches, track CI (queue/runner failures are infrastructure). **Plan next after merge**; keep `PLAN.md` current.

**Report each slice** with branch, commit range, exact totals, what was not done and the next decision; never claim an unobserved pass.

**Report friction.** Add a `Friction:` line to each slice report for concrete
  confusion/issues using nile or this repo (CLI/error/help, stale doc, API/guard,
  repeated workaround); file a `tickets/` item when actionable or repeated.

## Experts

Experts are protocol clients (`AGENTS.09`–`AGENTS.10`): write only `experts/<name>/`, never `nile.json`/`.nile/`
directly, never spawn ffmpeg; nile never reads `expert.json` or runs experts (`scripts/standards-boundaries.sh`). Runs
apply post-review with Agent provenance; `--propose-only` stops before apply; approve/skip/reject stay local and never
in MCP; experts never render; `nile-expert-kit` owns manifest/capability checks, run ledger, intents and stores.

## Model invariants

Guards: `Project::invariants`/`Document::invariants` (`crates/nle-core/src/project/invariants.rs`),
`History::apply` debug asserts, `Document::save` returns `ProjectError::Invariant`, and `crates/nle-core/src/document/tests/invariants*.rs`; registry
`AGENTS.11`–`AGENTS.24`.

Compatibility is none: `nile.json` v37 and history v40 reject old files, never migrate silently (`nile project migrate`
is explicit). Times are exact rationals; frames are 0-based (`[0, dur)`, last `dur - 1/fps`), frame→seconds through
`checked_frames_to_seconds`. Every write clamps clips to media; `Document::select_sequence` switches and save clamps
every sequence. Track-scoped edits are `*_on(project, track, …)` with plain names wrapping the first video track; stale
indexes return `TrackNotFound`; boundaries use `TrackNo`/`SegmentId` (`AGENTS.15`). A track is a sequence: trims/gaps
ripple, append-at-end is one gap, slivers floor/skip; base video is master (`edit::SyncPlan` → `apply_synced`), other tracks opt out with
`track sync N off`, overlays/audio stay local; linked `Clip.link` groups edit together across distinct tracks, mapped by timeline position while base sync skips link members. Speed is a rational rate crossed by `source_time`/`offset_of_source`;
CLI/TUI take percentages (`SpeedPercent`); retimes ripple/proxy non-1× clips. Transitions are opaque video-only blends
with contiguous sides at one rate; edge trims address the side segment and never delete a clip (one-frame clamp); see
`docs/pitfalls/transitions.md` and `docs/pitfalls/playhead.md`. Writes go through `History` (`save_and_reset_history`
rebuilds; `Change::Tracks` covers track/sync equality). State lives with the project (`nile.json`,
`.nile/project-<file>/{history,clipboard,analysis,cache}`, `.nile/config.json`); no scattered state. Pool/gaps
(`Mode::Pool`) keep selection, labels are 1-based, shorter tracks pad; one quantizer per axis
(`Viewport::col`/`marker_col`).

## Monitor and export

The monitor plays `composite_segments` (topmost material across unmuted tracks; black only where all gap), not the
active track; the active track drives edits. Proxy `edl://`-inexpressible spans through the export graph in
`.nile/project-<file>/cache/proxy` (`docs/pitfalls/mpv-ffmpeg.md`). Sequence `export_preset` is a setting
(revision/`manual_edits`, no undo). Export stays byte-identical for one video track + no audio (classic concat);
otherwise pad every track, overlay bottom→top (`black@0.0`/`yuva420p` upper gaps), `amix` and drop muted tracks. Jobs
are server state (`nile serve` owns records/snapshots, CAS submit, terminal-only cleanup, temp sweep).

## CV checks

CV products are source products: map output frame through the report to `(clip, source)`, then product grid and resolved
`Effect::geometry`. Blends are unverifiable: never sample a composite; keyed crop/scale/offset resolve via
`Effect::geometry`, `cover` via report canvas (`expect::tests`).

## Editing and TUI conventions

One catalog, four front-ends: every edit is an `Action` (`nle-core/src/action/mod.rs`) run by `run_action`; keys,
`:cmd`, CLI and serve share it (`:cmd` is the CLI grammar; defaults playhead/active track/clip-under except `:effect
--at`). New action = variant + `action_table!` row + matching `SPECS`/`Cmd` + both parity tests; session state stays
outside the catalog. CLI/TUI/serve share one `session/` load/edit/save path (contract
`crates/nle-cli/src/tests/session_boundary.rs`; anchoring in `session/playhead.rs`) and one interactive session per
project (`serve.lock`). `--clip N` finds the clip's own track; `--track` addresses positional targets (`TrackNo`
1-based, `SegmentId`). Range ops are catalog actions (`DeleteRange`/`YankRange`/`PasteRange` via `run_action`, never raw
ops); `DeleteRange` extracts by default, `--lift` leaves a gap; deleting a transition side removes the blend and
restores the survivor's handle. One message-line writer (`run_action`; `command_key`); case encodes ripple except visual
range deletes; `hints_for` is the single hint source and `:help` prints `COMMAND_HELP`. Panels forward actions; `M`
toggles pool; track changes retarget `enter` and keep preview. Import is yazi-first optional (`a`, else `:import`; never
shell out; probe on worker). Timeline panel sizes for every track (`panel_heights_with_info`; registry
`AGENTS.33`, `AGENTS.35`–`AGENTS.37`, `AGENTS.39`–`AGENTS.43`).

## Playhead

Normal edits follow the media frame; TUI armed extend lands on the edge while serve/one-shot Extend anchors by the media frame; undo/redo restore pre-edit; deletes keep offset or land
on the seam; a no-op never moves it; anchors survive while the segment does; each sequence keeps its `SequenceCursor`;
writes clamp to `last_frame`, never `end`; track/pool changes leave it. Guards: `docs/pitfalls/playhead.md`,
`Project::invariants`, `crates/nle-cli/src/tui/tests/playhead.rs` (`AGENTS.44`–`AGENTS.45`).

## Testing and debugging

Integration batteries (`tests/behaviour_*.rs`, `hostile_*.rs`, `fixtures.rs`) back unit tests; shared media at
`~/.cache/nile/fixtures-media` (bump `FIXTURE_REV` or delete). Split decide/apply (`plan_for_armed`/`apply_extend_plan`,
`commit_batch`/`run_commit_action`, `pool_step_target`/`pool_step`, `edit_anchor`/`reanchor_playhead`) so logic runs
without mpv/ffmpeg. TUI render tests use `ratatui::backend::TestBackend`; failures include the captured grid. Build distinguishing cases
(id≠index; two assets). The monitor sits behind `Mpv`; routing tests use `FakeMpv`. Guards: `scripts/check.sh`,
`crates/nle-core/src/document/tests/invariants*.rs`, `crates/nle-cli/tests/**` (`AGENTS.46`–`AGENTS.50`).
