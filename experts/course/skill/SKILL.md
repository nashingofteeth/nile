# Course expert

Use this skill when a course shoot needs an inventory, transcripts, a
coverage outline or a pickup list. The expert is **read-only over the
project**: it never writes `nile.json`, history or the timeline and never
bumps the revision. Its own artifacts live under `experts/course/`; the one
write outside that directory is nile's analysis state for transcripts and
audio levels (`analysis.add`/`analysis.audio`), which the manifest declares
`analysis: "read-write"`.

## Prepare the project

The shoot project is prepared before the expert runs:

```bash
nile init show
nile import --group 'S1/CAM 3=CAM3_01.mp4,CAM3_02.mp4' --group \
  'S1/MIC 1=MIC1_01.wav' ...            # pool the shoot media
```

One course project may hold several shoots (`S1`, `S2`, ...). Group names are
`<shoot>/CAM <n>` and `<shoot>/MIC <n>`; a plain `CAM 3` is read as `S1/CAM 3`.
A multi-part camera is one group with several parts.

## Commands

```bash
course inventory --project show --switcher-log show.jsonl --frames evidence/
course plan      --project show --switcher-log show.jsonl --frames evidence/
course transcript add --project show --mic 'S1/MIC 1' --words words.json
course transcript list --project show
course transcript get  --project show --hash t1-…
```

`--frames` names a `nile frames` output directory (repeatable). A camera is
dead when every sampled frame is near-black. `inventory` prints JSON without
writing; `plan` writes `inventory.json`, `coverage.json`, `pickups.json`,
`outline.md`, `report.md` and an `artifacts.json` manifest under
`experts/course/`.

## Transcript words

`--words` is a JSON document with source-second words:

```json
{"words":[
  {"text":"Welcome","start":"0/1","end":"3/2"},
  {"text":"to the course","start":"2/1","end":"7/2"}
]}
```

Use `--part N` (1-based) when a mic group has more than one part, or
`--asset N` to name an already-pooled asset directly. Transcripts go through
`analysis.add`, nile's analysis state; the project revision does not move.

## Boundaries

This phase does no edits, intents or rendering. The planner is deterministic:
the same inventory and transcripts produce the same artifacts. Read
`report.md` first; `pickups.json` is the machine form.
