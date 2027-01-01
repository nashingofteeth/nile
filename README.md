# nile

a terminal-native NLE

A TUI dashboard, an mpv monitor, vim-style keys, and FFmpeg underneath. The Rust
process stays light while ffmpeg and mpv do the decoding, rendering, and playback.

The project and command are **nile**; **`nle` remains as a symlink alias**.

## Features

- **A real timeline in the terminal** — trim, split, gap, delete, yank/paste,
  multi-track video and audio, transitions, and per-clip effects.
- **Vim-style editing** — counts, cuts/gaps navigation, extend mode, undo/redo,
  a command line, and a media pool with live file preview.
- **Fast previews** — mpv plays the composite; effects, speed changes,
  transitions, and mixed/overlaid spans are rendered once into a proxy cache.
- **One action catalog** — keys, `:cmd`, the CLI and serve share one model, one
  undo history, one playhead and one yank register.
- **Experts over the protocol** — an expert inspects, proposes with
  expectations, reviews evidence and applies derived sequences (or
  `--propose-only` stops at proposals); each applied intent is one undoable
  edit you review in the TUI, and `clipgen certify` proves the fixture loop.
  `nile intent preview` shows the exact clip diff, expectation verdicts and
  bounded evidence refs without writing the project.
- **Interoperability** — CMX3600 EDL and OpenTimelineIO import,
  OpenTimelineIO export for DaVinci Resolve, cut detection from a rendered
  file, frame-exact export.
- **Benchmark and MCP bridge** — `python3 scripts/benchmark.py` scores the
  2-cam fixture on invariants + perception; `nile-mcp` attaches read-only to a
  live server and exposes proposals, evidence, perception and checks over MCP.
- **Agent skill** — `nile skill install` installs a self-contained host-agent
  operator guide under `~/.config/opencode/skills/nile`.

Roadmap: [PLAN.md](PLAN.md); milestone history: [docs/history.md](docs/history.md).

## Requirements

- Rust with edition 2024 support
- `clang` — Xcode Command Line Tools on macOS; Linux links through `lld`
  (see `.cargo/config.toml`)
- **ffmpeg/ffprobe 9+** — the export passes its filter graph through
  `-/filter_complex`, which older ffmpeg (including Ubuntu 24.04's 6.x) lacks
- `mpv` for the interactive monitor

```sh
xcode-select --install                 # macOS: clang
brew install ffmpeg mpv yazi shellcheck
```

## Build and install

```sh
cargo build --release
./target/release/nile --help

# Install `nile`, `nile-mcp` and create the `nle` alias symlink
./scripts/install.sh

# Headless CLI only (no TUI/mpv; cargo feature `tui` off)
cargo build --release --no-default-features
```

If `nile` is not found after installing, `cargo install` put it in
`$CARGO_HOME/bin` (default `~/.cargo/bin`); add that directory to `PATH`.

## Versions

`nile --version` prints the product version **and** the formats it speaks, so
a binary can be matched to a project file without opening it:

```text
nile 0.4.0 (project v38, history v41, protocol v6, render 17, evidence 2)
```

Releases are git tags `vX.Y.Z` on `main`. The product follows SemVer `0.x`:
a minor bump for a schema/protocol/CLI-breaking change, a patch for fixes.
The schema constants (project/history/protocol/render/evidence) move
independently and are not the product version.

## Quick start

```sh
nile init
nile import intro.mp4 b-roll.mov
nile add intro.mp4 --in 2.5 --out 7      # trimmed clip at the end of track 1
nile add b-roll.mov --at 10              # creates a gap before it
nile add card.png --at 20                # a still image: a 5 s clip
nile edit                                # TUI + mpv monitor
nile export -o final.mp4
nile export-otio out.otio                # timeline handoff for DaVinci Resolve (OTIO)
nile still --at 12.5 --out frame.png     # one composite timeline frame as an image

# Pick another default for this directory (stored in .nile/config.json)
nile default trip.json
nile show                    # now uses trip.json
nile default --unset         # back to nile.json

# One command can override the directory default
nile -p other.json show
```

The project lives in `nile.json` (or the directory default); edits are saved
automatically. Shell commands and an open TUI adopt each other's changes;
`--project` overrides `.nile/config.json`. For a TUI-only start, skip
`nile init`: `nile edit` in a directory with no project opens an empty session
and creates `nile.json` on the first edit or import.

## Demo

`./demo.sh` builds the single canonical demo project, `demo-sandbox/nile.json`,
and exports `demo-sandbox/demo.mp4`; it exercises the current feature set, so
extend it rather than adding another demo. Maintenance: [docs/demo.md](docs/demo.md).

## TUI

Run `nile edit`. In a directory with no project it starts an empty in-memory
session (no `nile init` needed) and writes `nile.json` on the first edit or
import; an empty timeline opens without a monitor window and the status row
reads `empty` until material lands. If `nile serve` is live for this project,
the TUI attaches to its socket and sends edits through the protocol; without a
server it opens the file directly and owns the session lock, so a second TUI
or `nile serve` refuses until it exits. Attached mode keeps the server as the
single writer: agent edits arrive on the next poll, and `:import` uses
`media.add`, while `:add`/`:detect`/`:edl-import`/`:otio-import` are refused
until the server is stopped. The timeline shows one row per track; navigation
and edits follow the **active track**, while the monitor plays the composite
of every unmuted track. The keymap is vim-flavored rather than a vim clone:
motions use vim vocabulary, edits keep NLE mnemonics (`i`/`o` are trim in/out;
`c` cuts/splits the active track and `C` cuts every track; `s` opens the
sequence switcher). Commands that need processes (`:import`, `:export`,
`:detect`, `:edl-import`, `:otio-import`) run on a worker, so the monitor keeps playing; `:add` probes in-line.

### Transport and motion

| Key | Action |
|---|---|
| `space` | Play/pause |
| `h` / `l` | Seek −1 s / +1 s |
| `H` / `L` | Seek −5 s / +5 s |
| `f` / `F` | Step one frame |
| `j` / `k` | Next/previous cut |
| `w` / `b` | Next/previous clip start |
| `n` / `N` | Next/previous gap |
| `]` / `[` | Next/previous marker |
| `m` | Marker mode: playhead-following list; `a` add, Enter jump, `e` retitle, `x` delete, `c` resolve |
| `gg` / `G` / `0` | Start / end / start |
| `<` `>` (`,` `.`) | Clip start / clip end |
| `+` / `=` / `-` | Zoom timeline in / in / out |
| `z` | Toggle fit / closest zoom |
| `Ctrl-t` | Toggle timeline filmstrips |
| `Ctrl-b` / `Ctrl-f` | Pan timeline left / right |
| `3l`, `5j`, … | Vim counts: seek 3 s, jump 5 cuts |

Zoom is centred on the playhead; maximum zoom-in is one frame per column, and
`z` toggles between that close-up and fitting the whole timeline.

### Editing

| Key | Action |
|---|---|
| `i` / `o` | Trim in/out; uppercase (`I`/`O`) ripples |
| `c` | Cut/split the active track at the playhead |
| `C` | Cut every track's clip at the playhead (one undo) |
| `s` | Sequence switcher (also `:seq`; toggles) |
| `S` | Settings panel for the active sequence |
| `v` | Visual segment selection |
| `:transcript` | Transcript panel: words map to timeline ranges; `d` cut, `K` keep, Enter seek |
| `_` | Insert a gap (count = frames) |
| `dd` / `D` | Delete (leave a gap) / delete and ripple |
| `yy` | Yank clip or gap into the shared register |
| `p` / `P` | Paste-over / ripple-insert |
| `u` / `Ctrl-r` | Undo / redo |
| `t` / `T`, `<N>t` | Cycle tracks / jump to track N |

### Effects, transitions, and the pool

| Key | Action |
|---|---|
| `x` | Effects panel for the clip or adjustment layer under the playhead |
| `X` / `xx` | Cross-dissolve at the boundary (count = frames); `:transition dip --color …` for a color dip |
| `x` / `X` on a blend | Open the transition menu (type, color, frames, rate) |
| `r` on a blend | Open the transition menu focused on rate (50 = twice as long) |
| `M` | Open/close the media pool |
| `e` / `E` | Enter extend mode (replace / ripple) |
| `{` / `}` | Enter extend mode on the right/left side of a cut |
| `r` | Speed command prompt (100 = normal) |
| `R` | Reload the project from disk |

**Visual mode.** `v` selects whole segments on the active track; mouse dragging
across a track row builds the same inclusive range (columns quantized through
`Viewport::col`). Motions extend the range, `d` extracts it (ripples followers left)
as one undo step, `D` lifts it (leaves a gap of the same length), `y` copies it into
the shared register, and `p` pastes it at the playhead. `V` narrows to one segment.
The CLI expresses the same as `delete --from-seg A --to-seg B` (add `--lift` for the
gap), `yank --from-seg A --to-seg B`, and `paste --range`.

**Transcript panel.** `:transcript [HASH]` opens the words of the clip under the playhead (or a named `t1-…`); `j`/`k` move, `v` anchors a range, `d` cuts it, `K` keeps only it, and `Enter` seeks to the mapped timeline start. The CLI is `nile transcript show|cut|keep`; details in [docs/text-edit.md](docs/text-edit.md).

**Effects panel.** `x` opens on a media clip or adjustment layer under the playhead; both share one sequence id space, so effects, keyframes, nudges and the form address either target by id. `j`/`k` select, `Enter` or `1`–`9` edits, `d` drops, `D` clears. Add crop/scale/eq/offset/matte with `c`/`s`/`e`/`o`/`m`; LUTs and image mattes (`:effect image-matte --path FILE [--channel luma|alpha] [--invert]`) are CLI-only for now (key setup can edit their options).
A blank field keeps the applied value, one effect per kind (adding a kind again edits it), and every kind can carry keyframes. In an open effect or effect-key form, `←`/`→` nudge the focused numeric field and Shift/Ctrl uses the coarse step: eq 0.05/0.25 (temperature 100/1000 K), crop/scale/offset/matte 1%/10%, key time 1 frame/1 s. Existing rows apply live through undo history (one entry per effective press; none at a bound) while the form stays open; new forms stage nudges until Enter. Values clamp cleanly to model bounds, scale's aspect lock mirrors the other axis, and paths or the lock toggle ignore Left/Right; Esc closes without reverting live changes.
On a keyed effect, `K` opens the **effect-key editor** (Enter on a keyed effect does too): its keyframes appear on the marker row as magenta diamonds (same quantizer as the playhead) while open, and all Normal motions keep working; `↑`/`↓` select a key (jumping the playhead), `←`/`→` move it ±1 frame (digits count: `3→` = 3 frames), Shift/Ctrl+`←`/`→` move ±1 s, `m` snaps it to the playhead, `Enter` edits clip-relative time and that effect's parameters, `a` adds a linear key, `e` toggles linear/smoothstep ease, `x` deletes (keeping at least one key) and Esc/q returns to the effects panel. Collisions and leaving the clip refuse.

**Text titles.** `:text add "Opening title" --at 1 --dur 2` adds a rendered text segment on a video track (the only TUI entry; there is no key); `:text set "New title" --clip N` edits its content and style. Style flags are `--size-pct N` (percent of frame height), `--color #rrggbb`, `--background #rrggbb|none` (an opaque full-frame card), `--box-color #rrggbb|none`, `--align left|center|right`, `--position top|center|bottom` and `--font PATH` (default: a system font). A text trims, ripples, deletes, yanks/pastes and undoes like a clip; split, speed, extend, effects and transitions refuse it. Transparent text composites over lower tracks and is text over black on the base track; the monitor proxies text through the export graph (`docs/pitfalls/text.md`).

**Adjustment layers.** `:adjustment add --at 1 --dur 2 [--track N]` (or `--frames N`) creates a transparent, asset-free video segment whose effects grade the composite of all unmuted video tracks below its own track during its span, in bottom→top layer order. It starts with an empty stack; `x` over it (or `nile effect … --clip ID`) adds effects, keyframes and nudges through the same panel and action path as clips, and geometry resolves against the output canvas. It splits (both halves keep time-aligned keyed effects; the right half gets a fresh id), trims, ripples, deletes, yanks/pastes and undoes like a clip; speed, extend and same-track transitions refuse it, and tracks above or other segments on its own track are unaffected. On the base track it grades black. The monitor and export render adjustment spans as composites, and OTIO export emits a lossy gap with a warning (`docs/pitfalls/transitions.md`).

**Transition form.** Inside a blend, `x`/`X` open the menu on frames and `r` opens it on the
rate row. `Tab`/`↑`/`↓` move rows; `←`/`→` or `t` cycles dissolve/fade/dip (`t` completes named
colors), dip color accepts white/black/#rrggbb (white when switching to dip, current
color pre-filled), and Ctrl-u clears the focused field. Enter applies type/color and an optional
length or rate percent as one undo step; blank fields keep the current duration, invalid colors
or frames+rate together keep the form open, and Esc cancels.

**Media pool.** `j`/`k` move, `space` plays, `h`/`l` and `f`/`F` seek, `J`/`K`
jump between video keyframes. `i`/`o` set the source in/out at the preview
clock, `x` clears them, and `enter` inserts that range at the timeline cursor.
`d` removes the asset, `Ctrl-t` (or `:filmstrip on|off`) toggles the timeline
filmstrips, and `a` opens the import picker (yazi, or a pre-filled `:import`
line without it). From a fresh directory: `a` or `:import PATH` fills the pool,
`M` opens it, and `enter` inserts the selected asset; the first inserted clip
also sets the sequence's frame rate and canvas.

### Panels

`m` (or `:markers`) follows the playhead so every navigation key keeps its
meaning; a point marker is sequence-level, survives the clip under it, and
follows the timeline span a length-changing ripple inserts or removes.
`:history` shows the active sequence's undo stack; `:intent` is the review
queue: the selected proposal shows its diff, verdicts and bounded stills/audio/
report refs, `enter` accepts as one undoable edit, `a` approves, `s` skips,
`x` rejects with a reason, `n` annotates, and Tab compares same-base alternates.
`q`/Esc closes either.

A project can hold several **sequences** — separate timelines with their own
frame rate, canvas, fit, playhead, export preset and undo stack, sharing one
media pool. `:sequence ls` lists them sorted by name, `:sequence N` switches
by sequence id, `:sequence add NAME` creates one; `s` opens the same sorted
switcher (press `s` again, `q` or Esc to close it). In the switcher, `/` filters rows by name or id (Enter switches the
match, Esc clears), and digits build a chord — `17` then Enter switches to
sequence #17. Details: [docs/pitfalls/sequences.md](docs/pitfalls/sequences.md).

### Extend mode

`e`/`E` arms the boundary under the playhead — a gap on the right is preferred.
`{`/`}` arm the right/left side of a cut; either brace at a transition arms
the neighbour's real edge. Navigate to the target (the monitor shows the armed
material), then `e` commits (replaces what it crosses) or `E` inserts space.
`<`/`>` switch ends, `[`/`]` switch sides, Esc cancels.

### Playback and the monitor

When a sequence needs proxy renders, Play starts a 720p MPEG-TS stream over
loopback TCP at the playhead, so the monitor starts on the first encoded GOP;
pause or any seek cancels it and returns to the cached EDL. `nile edit
--no-stream` keeps the file-only path. `--monitor-pane` opens the monitor in a
Rex pane above the TUI on macOS (needs Rex and the `rex` CLI).

The monitor warms only a window around the playhead (2 s behind, 9 s ahead),
cut into chunks of at most 6 s so the first picture lands early; the status
row shows `proxies 2/5 · 43%` while it builds. The crocodile reacts to edits
(chomp delete, gulp insert, spit undo) and blinks when idle. Details:
[docs/pitfalls/mpv-ffmpeg.md](docs/pitfalls/mpv-ffmpeg.md).

## Command line

The `:` line shares the CLI grammar: `--at` defaults to the playhead, `--track`
to the active track, `--clip` to the clip under the playhead. One edit verb
differs: `:speed PERCENT --clip N` (CLI takes `<ID> <PERCENT>`, e.g. 50 = half); `nile remove
ID` is a CLI alias for `delete --clip ID` (no `:remove`). The
full CLI reference — project and media,
edits, effects, import/export, jobs, intents, serve and MCP — is
[docs/cli.md](docs/cli.md).

Most verbs are `nile <verb>`; these are not: `:detect` (`nile detect-edits`),
`:edl-import` (`nile import-edl`), `:otio-import` (`nile import-otio`),
`:purge` (`nile purge-stumps`), `:hist` (`nile history`), `:seq`
(`nile sequence`), `:jobs` (`nile job`). TUI-only commands:
`:markers`/`:marker`, `:note`, `:filmstrip`, `:reload`, `:w`, `:q`; `:help`
(or `:?`) prints the whole list.

## Editing rules

- Tracks are 1-based. `--track N` addresses position-based targets; `--clip N`
  finds the clip's own track.
- Trimming addresses the segment on its side: `i`/`I` the one ending at the
  playhead, `o`/`O` the one starting there. A trim never deletes a clip — at
  its opposite edge it keeps one frame and leaves a gap (or ripples). A gap is
  extended into, not trimmed.
- A blend is opaque, video-only, and part of both neighbours. Trimming beside
  it moves its near edge; a clip↔clip transition shortens the timeline, a fade
  to black does not; a retime scales each side's span, never its rate. Kinds:
  dissolve|fade|dip (`--color white|black|#rrggbb`); details: [docs/pitfalls/transitions.md](docs/pitfalls/transitions.md).
- Deleting a clip or gap beside a blend removes the blend too: `dd` leaves the
  visible span as a gap, `D` ripples it away, and the surviving side's borrowed
  handle is restored.
- Crop is a window (`x`/`y` top-left, `w`/`h` size), scale a percentage of the
  same box, offset a percentage of the way to the edge (100 = fully off-screen),
  matte a soft ellipse (`--feather` % radius), image-matte a mask image (`--path`, `--channel luma|alpha`, `--invert`);
  effects compose in add order and every kind can keyframe (a transition beside
  an animated effect is refused for now) — [docs/pitfalls/crop-keyframes.md](docs/pitfalls/crop-keyframes.md).
- The first video track is the master: a length-changing edit there shifts the
  same span on every other synced track; a non-base track opts out with
  `nile track sync N off` / `:track sync N off` or TUI Normal-mode `a` (gutter
  `v2-`, info `(sync off)`); overlay and audio edits stay local.

## Files and concurrency

The project is `nile.json` unless this directory sets another default. The
directory setting lives at `.nile/config.json` (written by `nile default`);
everything else is grouped beside the project by project file name:

```text
video/
├── nile.json
└── .nile/
    ├── config.json    # optional default_project for this directory
    └── project-nile.json/   # `project-` + the project file name
        ├── history.json
        ├── session.sock   # live serve socket (present while serving)
        ├── serve.lock     # single writer: serve, TUI or mcp
        ├── clipboard.json
        ├── view.json      # zoom, scroll, active track, pool source marks
        ├── analysis/
        │   ├── transcripts/  # content-addressed transcript words (t1-…)
        │   └── products/     # analyzer outputs (a1-…)
        ├── jobs/          # durable render jobs (id/job.json + snapshot, .next-id)
        ├── intents/       # expert proposals (<id>.json + .next-id)
        ├── approval.json  # expert approval policy (version 1)
        └── cache/
            ├── analysis/      # packed frame/audio samples (disposable)
            ├── proxy/         # rendered video proxies
            ├── audio/         # continuous preview audio masters
            ├── wave/          # cached audio peaks for the waveform
            ├── keyframes/     # cached video keyframe timestamps
            ├── thumbs/        # cached pool thumbnails (RGB)
            ├── still/         # cached preview stills
            ├── visual/        # clip stills + agent-facing manifest
            ├── filmstrip/     # cached timeline filmstrip sprites (RGB)
            ├── transcribe/    # cached transcription sidecars
            ├── perception/    # cached contact-sheet PPMs
            └── export/ · black/  # cached export chunks and black filler
```

Multiple projects in one directory get separate `.nile/<project-id>/` folders
(`<project-id>` is `project-` plus the file name, truncated at a character
boundary and hash-tagged past 232 bytes so the key stays one path component),
and symlinked spellings resolve to the real file's folder. Legacy adjacent
`*.history.json` files are read without writing until the first history save copies
one in; a legacy `*.clipboard.json` is read without writing until the first
register write (a yank), so a refused command never mutates state. The
timeline viewport, active track and pool source marks are saved in `view.json`
and restored next session. `nile cache prune` touches only the current
project's disposable cache, never `analysis/products/`.

The TUI watches the project, history, and register; a shell edit or seek is
adopted within a tick and is never overwritten unseen. Reloads wait while a
mode holds indices (extend, pool, `:` line), then apply in Normal mode.

## One action catalog, four front-ends

Every timeline edit is one `Action` in `nle-core`, executed by one runner:

| Front-end | For | Example |
|---|---|---|
| TUI keys | frequent actions | `c`, `dd`, `p`, `e`/`E`, `u` |
| TUI `:` line | every action | `:delete --at 3 --ripple` |
| CLI | every action | `nile delete --at 3 --ripple` |
| Protocol server | agents and scripts | `action.apply` with `{"actions":[{"action":"split",…}]}` |

Edits made in any front-end share undo history, the playhead, and the yank
register.

## Development

For quick local commits that skip the full gate: `scripts/fast.sh --init`, work
in `.worktrees/fast`, then `scripts/fast.sh "message"` (`--status`/`--sync`
inspect or reset it; agents can use `/fast-lane`); `scripts/harden.sh`
merges the batch once the gate passes. Details:
[docs/fast-lane.md](docs/fast-lane.md). Parallel agents: [docs/worktrees.md](docs/worktrees.md).

## Compatibility

Early software: old project/history files are rejected with a clear error
rather than silently misread; rebuild them with `./demo.sh`. Project files are
local state, not a distributed interchange format.

## License

MIT — see [`LICENSE`](LICENSE).
