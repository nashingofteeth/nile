---
name: nile
description: Drive the installed nile video editor CLI (nile.json timelines) to inspect, import, cut, trim, add effects or titles, transcribe and export. Use when the user asks to edit video or audio with nile or work on a nile.json project.
---

# nile operator skill

You operate the installed `nile` binary (`nle` is its alias) on the user's
media project. This skill is about *using* nile safely, not about developing
nile or authoring experts.

## Ground rules

- Change the project only through `nile` commands (or a JSON action batch via
  `nile action preview` / `nile action apply`). Never edit `nile.json`,
  history/clipboard/analysis sidecars, or anything under `.nile/` by hand.
- Never shell out to ffmpeg or ffprobe. nile wraps them: `nile probe`,
  `nile frames`, `nile sheet`, `nile still`, `nile export`.
- Do not open the TUI (`nile edit`) or start mpv; the human reviews there. Do
  not start `nile serve` or submit `nile job` renders unless asked. If a
  server/TUI is already running, nile routes edits through it; leave it alone.
- Do not run `nile project migrate` or upgrade a project unless asked. A
  version refusal is deliberate and protects the user's file.
- Read state before editing, make one logical edit per command, and verify
  cheaply before exporting. Exports are the slow, expensive step.

## Orient (read-only first)

```sh
nile --version          # binary version and project/history/protocol formats
nile show --json        # active sequence, revision, tracks, clips and ids
nile show               # compact timeline: [i] segments, #n clip ids
nile sequence ls        # timelines; the active one is marked *
nile edl                # composite preview URL (read-only)
nile <verb> --help      # exact flags; the installed binary is authoritative
```

Project file resolution: `--project FILE` (or `-p FILE`) wins; otherwise the
directory default from `.nile/config.json`; otherwise `./nile.json`. If there
is no project yet, `nile init` creates one (or run with an explicit `-p`).

## Workflow

1. **Read**: `show --json` / `show`, `sequence ls`, `edl`, `history`; note the
   active sequence, revision, frame rate, canvas, track numbers and clip ids.
2. **Plan the smallest edit** and address targets explicitly (`--track`,
   `--clip`, `--at`). Prefer deriving a sequence over destructive rewrites of
   the human's active timeline when the task is exploratory.
3. **Edit** with catalog verbs (`nile add`, `split`, `trim-in`, `delete`,
   `effect`, …). For several edits against one state, build a batch and run
   `nile action preview --file batch.json` before `nile action apply`.
4. **Verify** cheaply: `nile show`, `nile still --at T --out frame.png`,
   `nile frames ...`, `nile annotation check` where expectations exist.
   `nile undo` / `nile redo` step back.
5. **Export only when asked**: `nile export -o out.mp4 [--sequence N]
   [--preset preview|balanced|max]`, then `nile report out.mp4` if useful.

## Addressing quick rules

- Tracks are **1-based** on the CLI (`--track 2`); action-batch JSON is
  **0-based**. Clip ids (`#n`) are stable and come from `show`; `--clip N`
  finds the clip's own track. `--seg N` is a segment index, not an id.
- Frames are **0-based**. Times accept seconds (`12.5`) or timecode
  (`0:01:23.500`). `--at` defaults to the playhead in the TUI; the CLI does
  not follow a live playhead, so pass positions explicitly.
- The first video track is the master: length-changing edits there shift every
  synced track. Other tracks opt out with `nile track sync N off`; linked clips
  edit together. Base edits vs overlays/audio are explained in
  `references/rules.md`.
- Effects compose in list order and every effect kind can be keyed by calling
  it again with `--at TIME` (one key per call; `--ease` shapes that key).
  Transitions are opaque, video-only blends between contiguous neighbours.

## Refusals

nile validates before writing and refuses atomically: on a refusal nothing
changes. Read the message; it names the offending track, clip, id, time or
conflict. Recipes for the common categories are in `references/errors.md`.
Never hand-edit JSON to bypass a refusal.

## References

- `references/workflow.md` — command recipes for imports, cuts, effects and
  titles, derived sequences, transcripts, stills/checks and export.
- `references/rules.md` — the timeline model, anchors, linked/synced edits,
  effects, versions, sessions and batches.
- `references/errors.md` — refusal messages and what to do instead.
