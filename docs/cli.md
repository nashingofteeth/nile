# nile CLI

`nile` (and its `nle` symlink) is the command-line front-end. Every timeline
edit is also a TUI action; the TUI `:` line takes these flags, with `:speed`
as its one edit-verb exception (and the CLI's `remove ID` alias), and a few
process verbs named differently — `README.md` has both and the TUI tour;
the wire contract is `docs/pitfalls/protocol.md`.

Every command has `--help`. Times accept seconds (`12.5`) or timecodes
(`0:01:23.500`).

## Project and media

```sh
nile init
nile import intro.mp4 b-roll.mov
nile import footage/                      # immediate media files, one undo step
nile import --group "CAM 3" part1.mp4 part2.mp4
# one logical recording from ordered parts; one undo removes both
nile group ls                             # part count and group end
nile group rm 1                           # undoable; assets stay pooled
nile import-edl show.edl --media . --group "CAM 3=cam3_a.mp4,cam3_b.mp4"
nile import-otio show.otio --group "CAM 3=cam3_a.mp4,cam3_b.mp4"
nile import-edl extra.edl --media . --append  # add after the sequence end
nile import-otio extra.otio --append --track 2  # target another video track
nile import-edl audio.edl --media . --size 1280x720  # canvas for audio-only
# explicit parts join one recording (argument order; repeatable flag)
nile import "clip one.mp4" 'b roll.mov'   # quoted paths (the shell eats these)
nile add intro.mp4 --in 2.5 --out 7       # auto-imports; --linked adds video+audio pair
nile add b-roll.mov --at 10 --track 2     # tracks are 1-based
nile add card.png --out 8                 # a still image (default 5 s)
nile track add video                      # overlay track
nile track add audio                      # mixed on export
nile track sync 2 off                     # keep an overlay track local when the base ripples
nile track sync 2 on
nile track ls
nile sequence ls                          # timelines, active marked with *
nile sequence add Vertical --canvas 9x16 --fit cover --fps 30 --preset max
nile sequence derive --from 1 --name "Feed" --canvas 4x5 --fit cover --fps 24
                                          # snapshot copy, own undo, not active
nile sequence regenerate 2               # refresh the copy from #1's timeline
nile sequence regenerate 2 --force       # same, discarding the copy's edits
nile sequence regenerate 2 --preset max  # re-pin a legacy copy once
nile sequence regenerate 2 --inherit     # follow the source tier again
nile sequence fit 2 contain               # stretch|contain|cover
nile sequence audio-source 2 tracks       # mix (default) | tracks only
nile sequence preset 2 preview            # its default export tier
nile sequence preset 2 --inherit          # follow #1's tier again
nile sequence use 2                       # edits, undo and export follow it
nile sequence rename 2 "Vertical v2"      # display name; revision bump
nile sequence rm 2                        # timeline + notes + undo; last is refused
nile sequence audio --normalize           # -16 LUFS / -1.5 dBTP on the mix
nile sequence audio --fade-in 0.5 --fade-out 1  # undoable programme fades
nile export -o out.mp4 --gain-db 25       # static pre-gain + true-peak limiter
# A quiet source (>~18 dB lift) is safer with --gain-db than dynamic normalize.
nile default trip.json                    # directory default (.nile/config.json)
nile default --unset                      # back to nile.json
nile -p other.json show                   # one-command override
nile show                                 # or --json (the persisted project)
nile show --json --maps                   # add derived time and group maps
nile show --sequence 1                    # report another timeline
# Annotations: source notes are edit-proof; timeline notes follow clips
nile annotation add "check the cut" --asset 1 --time 1.5
nile annotation add "mic check" --group 2 --time 3  # group-clock time
nile annotation add "look here" --timeline --at 2.5 # clip-relative point
nile annotation add "this take" --timeline --at 2 --to 5 # range
nile annotation add --marker "Intro" --timeline --at 0  # sequence marker
nile annotation add --marker --timeline --at 12.5       # bare marker
nile annotation add --marker "Act 2" --timeline --at 30 --to 45 # clip-relative range
nile annotation retitle 3 "New title"   # blank "" clears a marker title
nile annotation retarget 23 --anchor '{"on":"sequence","time":"2/1"}'
# repair a timeline clip/source/sequence anchor after destructive edits
nile project migrate                      # v25/v26/v28/v29/v30/v31/v32/v33/v34/v35/v36/v37 project -> v38; reset pre-v41 history
# CHECK = cam|crop-stable|work-in-frame|subject-in-frame|words-complete|absent|no-sliver
nile annotation add --expect cam --asset 1 --timeline --at 2 --to 5
nile annotation add --expect crop-stable --max-move 10 --timeline --at 2 --track 2
nile annotation add --expect subject-in-frame --asset 1 --product a1-… \
  --label red --timeline --at 2 --to 5
nile annotation check --report final.mp4   # video or .report.json
nile annotation check --report final.mp4 --sequence 2 --id 3 --json
# exit 0 pass · 1 fail or unverifiable · 2 error
nile analysis import --asset 1 take.json    # prints the t1-… transcript hash
nile transcribe --asset 1 --audio mic.wav --diarize
nile transcribe --asset 1 --audio-group 2 --ranges "0:600,900..1200"
# 16 kHz proxy -> python/ml sidecars; words on asset 1's clock; --diarize turns JSONL
# --audio-group concatenates on the group clock; --ranges is action time grammar (cache reused; --force)
nile transcript show --transcript t1-… --track 1  # numbered words + mapped ranges
nile transcript cut --transcript t1-… --words 2:4  # cut selected words' timeline ranges
nile transcript keep --transcript t1-… --words 2:4 # keep them; cut unselected words
nile analysis analyze --asset 1 --duration 1 --fps 5 --width 32 --height 24
# samples the source window, runs the bundled mean-luma analyzer child, prints a1-…
nile analysis detect --asset 1 --duration 2 --fps 5 --label red
# the same host, a subject detector; the bundled colour-box child is a test
# double (exact labels red/green/blue/white/black). For real CV:
#   nile analysis detect --asset 1 --analyzer /abs/detector --label face
nile analysis analyze-audio --asset 1 --duration 1 --window 0.1
# per-window RMS/peak from the asset's audio (millionths of full scale);
# defaults to the probed rate/channels, else 48 kHz mono. For a real level
# analyzer: --analyzer /abs/analyzer (or NILE_ANALYZER), same as detect.
nile frames --asset 1 --duration 2 --fps 5 --width 64 --height 36 --out stills
# numbered PPM (P6) stills from the shared sample cache + stills/manifest.json
# (exact times, per-frame position, geometry, source signature); capped at 1000 frames
# and 256 MiB (the sampler ceiling; ~43 stills at 1080p), and refused before sampling. --manifest FILE writes it elsewhere.
nile frames --clip 2 --fps 2 --cache
# the clip's source span into .nile/project-<file>/cache/visual/seq-1-clip-2/;
# manifest v2 keys every still by clip, source frame and timeline frame.
# --sequence N selects a non-active sequence (ids repeat per sequence).
# --refresh discards that entry; a re-run prunes stills the manifest drops.
# The entry owns manifest.json (--manifest is for --out runs); a plain --out
# is never pruned.
nile sheet --asset 1 --start 0 --end 4 --cams 1,2,3 --columns 3 --out sheet.jpg
# one row per camera (at most 12) and one column per sample; rows come from
# CAM n groups (--cams filters) or explicit --cam N=FILE rows. --timestamps
# stamps each cell with its clip-relative column time (`0.0s`, `1.3s`, `2.7s`).
# Feed it to the clip expert with the matching column count:
#   clipgen plan --angles --judge-sheet sheet.jpg --judge-columns 3
nile still --at 12.5 --out frame.png
# one composite timeline frame (top layers, effects, transitions); --at is
# quantized to the containing frame, gaps are black, and --json prints
# sequence, timeline_frame, timeline_time, output, width and height.
# --sequence N picks a non-active sequence; the format follows the extension
# (.png, .jpg/.jpeg, .ppm, ...); an out-of-range --at is refused.
nile annotation add --expect words-complete --timeline --at 2 --to 5 --transcript t1-…
nile annotation ls                        # id, status, anchor and text
nile annotation resolve 1                 # undoable; rm deletes instead
nile remove 2                             # by clip id
nile media ls
nile media rm 3                           # only unused assets
nile cache prune [--days N] [--dry-run]   # this project's disposable cache
nile seek 12.5                            # shared playhead
```
## Timeline edits

```sh
nile split --at 3
nile split-all --at 3
nile trim-in --at 2 --ripple
nile trim-out --at 6
nile gap --at 4 --frames 30
nile delete --at 5
nile delete --clip 3 --ripple
nile delete --seg 2
nile yank --clip 3
nile paste --at 5 --ripple
nile delete --from-seg 0 --to-seg 1
nile yank --from-seg 0 --to-seg 1
nile paste --range --at 5
nile link 1 2                             # group clips on distinct tracks (A/V or multi-cam)
nile unlink --clip 2                      # detach one member (a two-member group clears both)
nile extend --clip 3 --edge out --to 8
nile speed 3 50                           # clip #3 at 50%
nile transition --at 3 --frames 20       # new: dissolve/fade/dip [--color C]; existing: omit kind/len to keep
nile undo / nile redo
nile history [--sequence N] [--limit N]   # read-only undo/redo log
nile purge-stumps
nile text add "Opening title" --at 1 --dur 2 --color #ffffff --size-pct 10
nile text add "Card" --at 4 --frames 45 --background #000000 --align center
nile text set "New title" --clip 4 --position bottom --font /path/to/font.ttf
nile adjustment add --at 1 --dur 2 --track 2  # transparent effect layer (or --frames N)
nile replace-range --at 4 --to 5 --track 1 --segments '[{"Clip":{...}}]'
# replace an interval with explicit segments; one undo step, sync/clamp applied
```

`--at` is the playhead in the TUI; `--to` may be negative (a gap head reaching
back past time 0). `nile show` prints `[i]` segment indices and `#n` clip ids.

## Effects

```sh
nile effect crop --clip 3 --x 10 --y 5 --w 80 --h 90
nile effect crop --clip 3 --at 2 --x 50 --y 0 --w 50 --h 75
# any effect kind can be keyed (--at); eq colour controls interpolate too
nile effect crop --clip 3 --at 2 --x 50 --w 50 --ease smoothstep
# the key's ease shapes the move ending there (linear is the default)
nile effect scale --clip 3 --w 50 --h 50
nile effect scale --clip 3 --at 1 --w 75 --h 75 --ease smoothstep
nile effect offset --clip 3 --x 10 --y -5
nile effect eq --clip 3 --brightness -0.2  # contrast/saturation default to 1
nile effect eq --clip 3 --temperature 4000 --tint 0.2 --highlights -0.2 --shadows 0.15
nile effect eq --clip 3 --at 2 --brightness 0.1 --temperature 5000  # keyed colour
nile effect eq --clip 3 --index 0          # replace row 0 (0-based)
nile effect lut --clip 3 --path grade.cube # 3D LUT (TUI: `:effect lut`)
nile effect rm --clip 3 [--index N]
nile effect clear --clip 3
```

Effects are rendered at export; the monitor plays a cached proxy for clips with effects, speed changes, transitions, or a picture size that differs from the sequence. Mattes are soft elliptical alpha windows (`nile effect matte --clip N --x P --y P --w P --h P [--feather P]`, default feather 10% of the radius): outside the ellipse the clip is transparent, revealing the track below or black, and keyed windows interpolate. Image mattes (`nile effect image-matte --clip N --path FILE [--channel luma|alpha] [--invert]`) read luma (white keeps, black hides) or alpha (opaque keeps) with optional inversion, scale to the effect canvas, multiply prior alpha and switch discrete path/channel/invert at keyed `--at` times; TUI add/edit is CLI-only like LUTs, while their key forms edit all three fields.
Adjustment layers (`nile adjustment add --at T (--dur T | --frames N) [--track N]`) are transparent video-only segments with an empty effect stack: `--clip ID` and the TUI `x` panel address both clips and adjustment layers (the sequence id space is shared). Their effects grade the composite of unmuted video tracks below during the span (bounds resolve on the output canvas); they split into keyed halves, trim/ripple/delete/yank/paste/undo, and refuse speed, extend and same-track transitions. OTIO export keeps their span as a lossy gap with an adjustment warning.
In the TUI, `←`/`→` nudge the focused numeric field of an open effect or effect-key form (Shift/Ctrl = coarse): eq 0.05/0.25 (temperature 100/1000 K), crop/scale/offset/matte 1%/10%, key time one frame/one second. Existing rows apply live as one undo entry per effective press; new rows stage until Enter, and `Esc` closes without reverting live nudges. Every unmuted audio-bearing track gets a cached peak waveform row directly beneath it (the active track is brighter). Effects compose in list order; crop, scale, offset and matte are percentages, every kind may carry keyframes; `eq` adds keyframeable temperature (1000–40000 K, neutral 6500), tint (±1, positive magenta), highlights and shadows (±1, neutral 0); neutral controls emit no extra filters (`docs/pitfalls/crop-keyframes.md`).
Transition edits (`nile transition` / `:transition`): an explicit kind changes the existing blend in place, omitted kind or length keeps its current values, and a new blend defaults to dissolve/12 frames; the TUI menu (`x`/`X`, `r` on a blend) edits type, dip color, frames or rate percent in one undo step (`docs/pitfalls/transitions.md`).

## Action batches

An action batch is the validated, undoable way to make several timeline edits
at once (the same JSON `action.preview` / `action.apply` and MCP
`action_preview` / `action_apply` use). Read the project, prepare a batch, preview,
apply, then undo if needed:

```sh
nile show --json > project.json
# write batch.json: {"base_revision": 7, "from": "0/1", "actions": [...]}
nile action preview --file batch.json --json   # no writes; prints the diff
nile action apply --file batch.json --json     # one undo step + one save
nile history --sequence 1                      # one done "batch: ..." entry
nile undo                                      # restores the pre-batch model
```

- `--file -` (or omitting `--file`) reads stdin; `--revision N` overrides the
  batch `base_revision`; `--from TIME` overrides its optional rational `from`.
- Every action is a catalog object (`{"action":"replace_range",...}`) and
  times are exact rationals (`"1/2"`) or seconds; tracks are **0-based** in
  batches while CLI flags are 1-based; clip ids come from `nile show --json`.
- `nile action catalog --json` prints one canonical wire example per action
  slot from `Action::sample_actions()`; MCP's action schema points at it.
- Explicit ids on `paste` (`segment`) and `replace_range` (`segments`) are
  accepted when unused, unique in the batch and not `u32::MAX`; `0` keeps the
  fresh-id sentinel. `preview`/`apply` report `created` ids in timeline order,
  so a later action in the same batch can target an explicit id:
  `{"action":"paste","track":0,"at":8,"ripple":true,"segment":{"Clip":{...,"id":42}}}` followed by `{"action":"add_effect","track":0,"clip":42,...}`.
- `replace_range` (`--at A --to B --segments JSON` on the CLI) replaces an
  interval with clips/gaps/text/transitions, preserving surviving ids and using
  the normal sync/ripple and source-tail clamp. Its `segments` carry full
  keyed effects (for example a keyed `Crop` with `keys` and optional
  `origin`); invalid effect keys are refused before any mutation, and a range
  overlapping an existing transition is refused rather than cutting its
  handles.
- `annotation_retarget` (`nile annotation retarget ID --anchor JSON`) repairs
  a timeline anchor. A batch that leaves a timeline annotation dangling is
  refused atomically naming the annotation id and offending clip/source time;
  put the retarget after the edit in the same batch (especially when it targets
  a clip id created by that edit; a retarget before the edit validates against
  the pre-edit project).
- A stale `base_revision` is a CAS refusal (`revision conflict`, `-32001` on
  the wire). `preview` writes nothing; `apply` is atomic and saves the project
  and history once. When `nile serve`/the TUI owns the project socket, the
  CLI routes through that live session; otherwise it uses the guarded local
  session and refuses a file that changed since load instead of clobbering it.
  Re-read with `nile show --json` and retry after a conflict.

## Import, detect, and export

```sh
nile import-edl sequence.edl --media ~/footage
# Cuts only: dissolves/wipes/keys become cuts (each reported); black becomes
# a gap; zero-length events are skipped. --fps/--src-offset/--map/--size/--force.
nile import-edl extra.edl --media ~/footage --append
# --append adds after the current sequence end instead of replacing the project;
# --track N picks another video track, keeping its mute state. An EDL with only audio
# channels imports as an empty video track plus audio and needs --size WxH for export's black canvas.
nile import-otio sequence.otio
# OpenTimelineIO e.g. a Kdenlive export; media paths come from the file;
# --media/--remap/--fps/--size (audio-only OTIO needs --size WxH like an audio-only EDL).
# Kdenlive conforms, LinearTimeWarp time_scalar and SMPTE_Dissolve clip
# transitions import; Stack point markers become sequence markers (other transitions/range markers warn).
nile import-otio extra.otio --append
# --append is shared by the EDL/OTIO/ATEM importers and `detect-edits`; --force conflicts with it (replace).
nile export-otio out.otio                # DaVinci Resolve 18.5+ timeline handoff
nile export-otio out.otio --bake-effects # render effect spans onto a top track
nile export-otio - --sequence 2          # stdout; another sequence, active unchanged
nile export-otio out.otio --strict       # refuse if anything is lossy
# clip dissolves + sequence markers map; effects/text/adjustments/other blends, track sync-off and clip link groups warn
# Timeline.1/Stack.1/Track.1/Clip.2/Gap.1/Transition.1/Marker.2: tracks,
# mute state, cuts, gaps, clip Dissolve transitions, sequence point markers,
# media file:// URLs (with embedded start-timecode offsets) and LinearTimeWarp for non-1× speed. Effects/keyframes,
# text, adjustments, unmapped transitions/markers, track sync-off and clip link groups warn and keep timeline timing
# (effects dropped, same-length gaps); --strict refuses before writing and leaves existing output untouched.
nile import-atem show.jsonl --media ~/footage
nile import-atem 261123_Amaranth.drp      # ATEM live-edit .drp log (same JSON lines)
# An ATEM switcher-state log (JSON lines; manifest or header videoMode supplies the fps
# when --fps is omitted). Camera cuts become one video track, long recordings numbered
# parts on one show timeline, each camera one media group. --manifest (or <log dir>/.clipgen/manifest.json)
# supplies ISOs/part lengths; --map NAME=PATH overrides a source. Audio: the log dir's
# Audio Source Files MIC 1 parts (01, 02, ...; not MIC 10 or copies) land back to back
# on the audio track (none = video only); --audio FILE overrides, --no-audio skips.
# --append/--track/--size as above (append keeps --size/fps, conflicts refused; without video, --size is the canvas).
nile detect-edits edit.mov [--list]
nile detect-edits edit.mov --append --track 2
# One clip per detected shot; black spans become gaps. Tune with --threshold/--min-shot/--black-min/--no-gaps/--video-only/--fps/--force.
nile export -o final.mp4                   # the active sequence's stored preset
                                          #   (balanced by default)
nile export --sequence 2 -o vertical.mp4   # that timeline's own preset
nile export -o fast.mp4 --preset preview   # explicit flag wins; hardware 6M
nile export -o master.mp4 --preset max     # x265 medium CRF 20
# Each sequence stores a default tier (`nile sequence preset ID TIER`); `--preset` overrides it for this export only.
nile report final.mp4                      # frame map written beside the export
nile report final.mp4 --json               # the full report sidecar
# Preview uses VideoToolbox on macOS and the first /dev/dri/renderD* on Linux
# (override with NLE_VAAPI_DEVICE); hardware failure retries on CPU. Explicit
# overrides: --encoder cpu|vaapi|qsv|videotoolbox|x265|svt-av1, --crf N,
# --encoder-preset P, --bitrate B.

nile export -o final.mp4 --parallel 2      # chunked export, opt-in
# Chunks split at cut points/transition midpoints, render independently, stream-copy
# video and encode audio once at the mux; cached in .nile/<project-id>/cache/export
# (repeat exports reuse chunks) and falls back to one encoder unless segment durations
# and source cuts are on the frame grid. A failed hardware chunk retries the run on
# CPU; auto mode stays single-worker (local tests showed no gain). A sequence with
# audio post (normalize/fades) also chunks as plain PCM, the final mux applying the
# chain once over the joined programme before its single AAC encode.

nile bench [--runs N] [--preset preview|balanced|max] [--parallel N]
# Renders to a temp file and reports wall time and effective fps.
```

## Durable jobs (needs `nile serve`)

```sh
nile job submit -o final.mp4 [--sequence N] [--preset TIER] [--crf 22] [--batch ID]
nile job batch --output-dir renders/ [--batch ID] [--sequence 2 --sequence 1] [--preset TIER]
# No --preset: submit uses the target sequence's stored tier; batch gives
# every sequence its own. An explicit flag applies to the whole batch.
nile job ls [--batch ID]                    # id, state, progress, output, batch
nile job show 1                            # the full record as JSON
nile job watch 1                           # follow live progress to terminal
nile job cancel 1 | nile job cancel --batch ID  # drop queued or kill render(s)
nile job rm 1                              # delete a terminal record + snapshot
nile job prune --keep 5 [--older-than 30] [--batch ID]  # keep newest terminal jobs
```

`nile export` stays synchronous and file-based. `nile job submit` instead
snapshots the server's current project and queues it: the render keeps working
after the shell exits, survives a server restart when still queued, and never
silently resumes a job that was mid-render. One export runs at a time, oldest
first. A finished job keeps its report beside the output
(`final.mp4.report.json`) and links it from the record. `nile job watch ID`
follows one job over the server's live event stream (no polling). The TUI's
`:jobs` panel is the same queue; `x` cancels, `o` points at the report.

State lives under `.nile/<project-id>/jobs/<id>/` as `job.json` (the record)
plus `project.json` (the submit-time snapshot); `nile job rm` removes both for
a terminal job, and queued or running jobs must be cancelled first.

`nile job prune --keep N [--batch ID]` deletes **terminal** jobs beyond the
newest N (within `ID` when given); `--older-than DAYS` additionally requires
a finish/creation older than that window. Queued/running jobs are never pruned,
and ids are never recycled (`jobs/.next-id` is the high-water mark).

`nile job batch --output-dir DIR [--batch ID] [--sequence ID]...` queues one
job per sequence into `DIR`, named `sequence-<id>.mp4`, all sharing a batch
id (generated per invocation or `--batch ID`; `job submit --batch ID` joins a
group). Duplicate/unknown ids and existing files refuse before any job.
`job ls [--batch ID]` lists/filters it; `job cancel --batch ID` cancels its
live jobs and `job prune --batch ID --keep N` retains within it. A submit
refuses a live/on-disk output; mid-batch failure names the batch and queued jobs.

Publish, CAS, cancel-race and retention edge cases are specified in
`docs/pitfalls/protocol.md`.

## Expert intents (propose · apply)

An expert proposes through `intent.propose` (or the typed client) and applies
the proposed intent directly; a human reviews the resulting sequences in nile
and leaves notes/adjustments. `--propose-only` is the expert-side alternative
that stops before applying. Intents live beside the project under
`.nile/<project-id>/intents/`, never inside `nile.json`.

```sh
nile intent ls [--sequence N] [--json]  # id, state, expert, target, counts, alternate
nile intent show 1 [--json]             # brief, primary + alternate actions, expectations, artifacts
nile intent preview 1 [--json]          # diff, expectation verdicts, bounded evidence refs, provenance
nile intent apply 1 [--base-revision R] # one undoable edit; CAS against the project
nile intent approve 1                   # optional legacy human transition
nile intent skip 1 [--policy ID] [--reason TEXT]
nile intent reject 1 [--reason TEXT]    # human only
```

Propose, approve, skip and reject never bump the project revision. Expert runs
apply proposed intents directly; the legacy approve/skip transitions stay
optional, with approve/reject human-only and skip gated by the approval policy
(`skip_by` allowing `"human"`, or `"policy"` with a matching expert policy). `nile intent preview` is a read that refuses a stale proposal before simulating: it prints the
structured diff, playhead/anchor consequence, expectation verdicts, bounded evidence refs (stills, contact sheet, audio summary, projected reports) and provenance without writing the project; `--json` prints the wire-shaped preview object. `nile intent apply` refuses a stale proposal and a
moved project, applies the intent's sequence plan and action batch as one undo
entry, attaches its expectations as ordinary annotations, saves, and marks it applied. In the TUI, `:intent` shows the same preview evidence; Enter accepts as one undoable edit, `a` approves, `s` skips, `x` rejects with a reason, `n` edits the review note, and Tab/Shift-Tab cycles same-base alternates. The store contract is `docs/pitfalls/intents.md`.

The client-side expert toolkit (`crates/nle-expert-kit`), the post-review run contract and its API are `docs/experts.md`.

## One-shot tools and logging

```sh
nile probe clip.mp4 [--json]
nile trim clip.mp4 --in 2.5 --out 7 -o cut.mp4 [--encoder cpu|vaapi|qsv|videotoolbox|x265|svt-av1] [--copy]
nile edl                                  # composite URL the monitor plays
nile edl --track N                        # one track (debugging)

NLE_LOG=/tmp/nle.log nile edit            # timestamped diagnostics

nile skill print                          # bundled operator SKILL.md (no project)
nile skill install [--dir DIR]            # OpenCode global skill dir, or DIR
```

`nile skill` is the embedded, self-contained operator guide for host agents; it
refuses `--project`. `install` atomically writes `SKILL.md` and `references/`
to `${XDG_CONFIG_HOME:-$HOME/.config}/opencode/skills/nile` (or `--dir`).

## History and diagnostics

```sh
nile history                        # active sequence, newest applied first
nile history --sequence 2 --limit 5 # another stack, newest N rows
nile history --json                 # the history.list shape

nile edit --dump [--dump-size 100x30] [--dump-keys "llx"]
```

`nile history` reads the project and its undo sidecar like `nile show`: no
session lock, no save and no revision change. A legacy adjacent
`<stem>.history.json` is read in place when the current sidecar is absent;
the read never migrates or rewrites it. A corrupt or old-version sidecar is
reported as an error, not mistaken for an empty log. Applied edits come first,
newest first, then redo entries in redo order; `── now ──` separates them.
Each row carries the 1-based position in its own stack, a relative age
(`12s`, `3m`, `2h`, `4d`), the actor (`human`, `nile-serve`, `nile-mcp-editor`, or
`analysis:<name>`), the description and the recorded playhead frame.
**Provenance** is recorded when an edit happens, not when it is reviewed, so
undoing or redoing a change never rewrites who made it or when.

`--dump` renders the TUI once without mpv, feeds the keys (`\n` = Enter,
`\e` = Esc), and prints the model state plus a grid with a column ruler.
Read-only: it runs on a copy and never changes the project. In a directory
with no project it renders the empty session `nile edit` would open and leaves
`nile.json` unwritten. `nile edit` itself
takes `--no-stream` (file-only monitor path) and `--monitor-pane` (mpv in a Rex
pane, macOS); the transport is in `README.md`.

## Server and MCP

```sh
nile serve                                # .nile/<project-id>/session.sock
nile serve --stdio                        # pipe mode for scripts/tests
nile serve --stdio --no-lock              # opt out of the session lock (tests)
nile mcp --project nile.json              # Model Context Protocol on stdio
```

`nile serve` exposes the loaded project over JSON-RPC 2.0, one object per
line, on the project's Unix socket (or stdin/stdout with `--stdio`). One
server per project owns `serve.lock`, in either mode; a second `nile serve`
refuses unless the second is `--stdio --no-lock`. Connections
serialize their calls through one handler, except analysis runs (they resolve
under it and sample outside it, so a slow detector does not block other
clients). Call `hello` first, then `project.show`, `timeline.edl`,
`sequence.list|use|add|derive|regenerate|preset|fit|audio|audio_source`,
`media.list|add`, `playhead.set`, `annotation.list|check`,
`analysis.add|detect|audio|run|list|get`, `action.preview`, `action.apply`,
`undo`, `redo`, `history.list`,
`intent.list|get|propose|preview|approve|skip|reject|apply`, or the durable
`job.submit|list|get|cancel|remove|prune`. Actions apply to the active
sequence; add media and a second sequence first, then switch to it:

```json
{"jsonrpc":"2.0","id":1,"method":"hello"}
{"jsonrpc":"2.0","id":2,"method":"media.add","params":{"base_revision":4,"paths":["footage/take2.mp4"]}}
{"jsonrpc":"2.0","id":3,"method":"sequence.add","params":{"base_revision":5,"name":"Vertical","fps":"30/1","video":{"width":1080,"height":1920}}}
{"jsonrpc":"2.0","id":4,"method":"sequence.use","params":{"id":2}}
{"jsonrpc":"2.0","id":5,"method":"action.apply","params":{"base_revision":6,"actions":[{"action":"split","track":0,"at":1.0}],"from":"1/2"}}
```

`action.preview` and `action.apply` both return a structural `diff`, clamp
`warnings` and the exact `anchor` used; apply also names the created segment
ids. Analysis calls sample one
**pooled asset id** and return an `a1-…` product hash; a remote request may name
only an allowlisted analyzer, never a path. Error codes, sampling rules and the
event order are in `docs/pitfalls/protocol.md`.

The wire is pre-1.0 and may change. One server is the single writer for the
project; one-shot CLI edits remain file-based, and the server reloads a file
they change before its next call, so the stale `base_revision` conflicts
instead of overwriting them. The reverse also holds: a CLI that loaded before
a server save refuses its own save with "changed on disk" rather than
overwriting the server's edit. In `--stdio` mode `stdout` is protocol-only;
logs go to stderr or `NLE_LOG` in both modes. The full contract, including
error codes and event order, is `docs/pitfalls/protocol.md`.

`nile mcp` is the in-process editor MCP surface (separate from `nile-mcp`) over
MCP (JSON-RPC 2.0, NDJSON stdio), using the `nile serve` handler — same
preview/apply seam, undo, save policy and CAS — and taking `serve.lock` owner
`mcp` (a TUI, server or second MCP cannot edit). Tools: `project_show`,
`sequence_list`, `sequence_use`, `action_preview`, `action_apply`,
`annotation_list`, `history_list`, `job_list`, `job_get`; actions use the
catalog wire form, one undo step per batch, tracked `base_revision`, conflicts
as `isError` `-32001` (re-read with `project_show`); `job.submit`/live events
are absent and reads never dispatch. The read-only `nile-mcp --project
nile.json` attaches to a running server socket (no lock/file opens), with its
own catalog: `intent_list/get/preview`, `look_sheet`, `listen_transcript/levels`,
`expectation_catalog/check`; no writer/action/job/approval/apply tools. The
surfaces share no registry; `python3 scripts/benchmark.py` scores the 2-cam
fixture on invariants + perception. Shapes: `docs/pitfalls/protocol.md`.
