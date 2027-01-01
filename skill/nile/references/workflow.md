# nile recipes

All commands are read/write through the installed `nile`. Pass `-p FILE` when
the project is not the current directory's `nile.json`/default. Run
`nile <verb> --help` before using a flag not shown here.

## Project and media

```sh
nile init                                  # create nile.json here
nile import intro.mp4 b-roll.mov           # probe and add to the media pool
nile import footage/                       # immediate media files, one undo step
nile import --group "CAM 3" part1.mp4 part2.mp4  # one logical recording
nile probe clip.mp4 [--json]               # inspect streams/codecs
nile media ls                              # pooled assets and ids
nile add intro.mp4 --in 2.5 --out 7        # auto-import; place on track 1 end
nile add b-roll.mov --at 10 --track 2      # gap created to reach --at
nile add card.png --out 8                  # still image clip (default 5 s)
nile add intro.mp4 --linked                # video + audio pair on audio track
```

## Rough cut

```sh
nile split --at 3                          # split at the playhead/position
nile split-all --at 3                      # split every track
nile trim-in --at 2 --ripple               # trim in-edge; ripple followers
nile trim-out --at 6
nile delete --clip 3 --ripple              # remove clip #3, close the gap
nile delete --at 5                         # delete under a timeline position
nile gap --at 4 --frames 30                # insert a gap
nile yank --clip 3
nile paste --at 5 --ripple
nile speed 3 50                            # clip #3 at 50% (100 = normal)
nile extend --clip 3 --edge out --to 8     # extend using available handle
nile undo
nile redo
nile history --limit 5                     # read-only undo/redo log
```

Use `nile show` to see `[segment index]` and `#clip id`; a trim never deletes
a clip (it clamps to one frame and leaves a gap/ripple as documented).

## Tracks, transitions, effects, text, markers

```sh
nile track add video
nile track add audio
nile track ls
nile track mute 2
nile track sync 2 off                      # keep an overlay local on base ripples
nile transition dissolve --at 3 --frames 12
nile transition fade --at 3 --frames 15
nile effect crop --clip 3 --x 10 --y 5 --w 80 --h 90
nile effect scale --clip 3 --w 50 --h 50
nile effect offset --clip 3 --x 10 --y -5
nile effect eq --clip 3 --brightness -0.2 --contrast 1.1
nile effect eq --clip 3 --at 2 --brightness 0.1 --temperature 5000  # one key per call
nile effect lut --clip 3 --path grade.cube
nile effect rm --clip 3 --index 0
nile effect clear --clip 3
nile text add "Opening title" --at 1 --dur 2 --color "#ffffff" --size-pct 10
nile text set "New title" --clip 4 --position bottom
nile adjustment add --at 1 --dur 2 --track 2   # transparent grading layer
nile annotation add --marker "Intro" --timeline --at 0
nile annotation add "check the cut" --asset 1 --time 1.5
nile annotation ls
nile annotation resolve 1
```

Effects render at export; the monitor uses cached proxies. Text segments trim,
move and delete like clips but refuse split, speed, effects and transitions.

## Sequences (multiple timelines)

```sh
nile sequence ls
nile sequence add Vertical --canvas 9x16 --fit cover --fps 30 --preset max
nile sequence derive --from 1 --name "Feed" --canvas 4x5 --fit cover --fps 24
nile sequence use 2                        # edits/undo/export follow this one
nile sequence fit 2 contain                # stretch|contain|cover
nile sequence preset 2 preview             # default export tier
nile sequence audio --normalize            # -16 LUFS / -1.5 dBTP programme mix
nile sequence audio --fade-in 0.5 --fade-out 1
nile sequence audio-source 2 tracks        # mix (default) | tracks only
nile sequence rename 2 "Vertical v2"
nile sequence rm 2                         # last sequence is refused
```

`sequence derive` makes an inactive snapshot copy with its own undo; switch to
it with `sequence use` before editing or exporting it.

## Transcripts and word-based cuts

```sh
nile transcribe --asset 1 --audio mic.wav --diarize
nile analysis import --asset 1 take.json   # ingest an existing transcript
nile transcript show --transcript t1-... --track 1
nile transcript cut --transcript t1-... --words 2:4   # cut those words' ranges
nile transcript keep --transcript t1-... --words 2:4  # keep them; cut the rest
```

Transcription needs the Python/ML sidecar; if it is unavailable, say so rather
than replacing it with raw ffmpeg. Transcript hashes are printed by
`analysis import`/`transcribe` and start with `t1-`.

## Inspect and verify

```sh
nile still --at 12.5 --out frame.png       # one composite timeline frame
nile frames --asset 1 --duration 2 --fps 5 --width 320 --height 180 --out stills
nile sheet --asset 1 --start 0 --end 4 --cams 1,2 --columns 3 --out sheet.jpg
nile edl --track 2                         # one track's preview URL
nile report out.mp4                        # render report beside an export
nile annotation check --report out.mp4     # expectation verdicts; exit 0/1/2
```

## Action batches (several edits, one undo entry)

```sh
nile show --json                           # read revision and explicit ids
# write batch.json:
# {"base_revision": 7, "from": "0/1", "actions": [{"action": "split", "track": 0, "at": 3}]}
nile action preview --file batch.json --json   # no writes; prints diff
nile action apply --file batch.json --json     # one undo step + one save
nile action catalog --json                     # canonical example per action
```

Batch JSON tracks are 0-based, times are exact rationals (`"1/2"`) or seconds,
and `base_revision` must match the current revision (copy it from
`show --json`). A stale revision is refused; re-read and rebuild the batch.

## Export and jobs

```sh
nile export -o final.mp4                   # active sequence, stored preset
nile export --sequence 2 -o vertical.mp4   # another sequence; active unchanged
nile export -o fast.mp4 --preset preview   # explicit tier override
nile export -o out.mp4 --gain-db 25        # static pre-gain + limiter
nile export-otio out.otio                  # Resolve handoff timeline
nile export-otio out.otio --strict         # refuse if lossy
```

Jobs are server-owned and only when the user asks (requires a running
`nile serve`): `nile job submit -o out.mp4`, `nile job ls`,
`nile job watch ID`, `nile job show ID`, `nile job cancel ID`.
