# Course expert

Use this skill when a course shoot needs an inventory, transcripts, a
coverage outline or a pickup list. The expert is **read-only over the
project**: it never writes `nile.json`, history or the timeline and never
bumps the revision. Its own artifacts live under `experts/course/`; the one
write outside that directory is nile's analysis state for transcripts, audio
levels and the frame sample cache (`analysis.add`/`analysis.audio`/`nile
frames`), which the manifest declares `analysis: "read-write"`.

## Prepare the project

The shoot project is prepared before the expert runs:

```bash
mkdir -p show
nile --project show/nile.json init
nile --project show/nile.json import --group 'S1/CAM 3' \
  CAM3_01.mp4 CAM3_02.mp4
nile --project show/nile.json import --group 'S1/MIC 1' \
  MIC1_01.wav MIC1_02.wav
```

`--group` takes the group name and then its ordered files; a group needs at
least two parts. One course project may hold several shoots (`S1`, `S2`, ...).
Group names are `<shoot>/CAM <n>` and `<shoot>/MIC <n>`; a plain `CAM 3` is
read as `S1/CAM 3`. A multi-part camera is one group with several parts.

## Commands

```bash
course inventory --project show --switcher-log show.jsonl --frames evidence/
course plan      --project show --switcher-log show.jsonl --frames evidence/
course outline --note outline.md
course steps   --note outline.md
course excerpts --note outline.md --transcript segments.json [--hits hits.json] [--item ID]
course verdicts --item ID --transcript segments.json --verdicts verdicts.json [--note outline.md]
course classify --item ID --evidence evidence.json [--note outline.md] [--transcript segments.json --verdicts verdicts.json] [--visual visual.json]
course map-prompts --shoot S1 --transcript segments.json [--note outline.md] [--max-chars N] [--overlap N]
course merge-hits --shoot S1 --answers answers.json [--note outline.md] [--duration N] [--cap N] [--signal-cap N]
course classify-map --shoot S1 --answers answers.json [--note outline.md] [--duration N] [--cap N] [--signal-cap N] [--visuals FILE] [--transcript segments.json --verdicts verdicts.json]
course verify-plan --coverage coverage-map.json [--durations durations.json] [--pad N] [--max N]
course [--project DIR] audio-scan --shoot NAME [--coverage FILE] [--window N]
course audio-verify --seconds FILE [--takes FILE | --coverage FILE --shoot NAME] [--mean-db N] [--max-db N] [--silent-seconds N] [--duration N]
course verify --nile-project nile.json --inventory inventory.json --coverage coverage-map.json --out evidence [--verify verify.json] [--force] [--pad N] [--max N] [--nile BIN] [--fps RATE] [--width N] [--height N] [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N] [--python BIN] [--script FILE] [--timeout N]
course verify-score --frames frames.json [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N]
course verify-cv --frames-dir DIR [--cam N] [--face-cam N] [--work-cams 2,3] [--min-luma N] [--motion-min N] [--python BIN] [--script FILE] [--sheet FILE] [--timeout N]
course note --existing results.md --generated generated.md [--begin TEXT] [--end TEXT]
course pickups --coverage coverage-map.json [--evidence-prefix TEXT]
course pickup-list --coverage coverage-map.json [--evidence-prefix TEXT]
course materials --coverage coverage-map.json [--inventory inventory.json] [--verify verify.json] [--evidence-prefix TEXT] [--generated-at TEXT]
course report --coverage coverage-map.json --out DIR [--inventory inventory.json] [--verify verify.json] [--note outline.md]
course map --shoot S1 --transcript segments.json [--note outline.md] [--duration N] [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID] [--timeout N] [--concurrency N] [--dry-run] [--no-cache]
course steps-run --coverage coverage-map.json --transcript segments.json [--note outline.md] [--cache DIR] [--miner opencode|fixture] [--fixture FILE] [--model ID] [--timeout N] [--max-chars N] [--concurrency N] [--dry-run] [--no-cache]
course transcript add --project show --mic 'S1/MIC 1' --words words.json
course transcript list --project show
course transcript get  --project show --hash t1-…
```

`course outline` parses the three-section course note into the canonical
19-item catalog (5 tools, 10 stitches, 4 skills), keeping bullet order and
labelling extra bullets as `tools.extra-N`/`stitch.extra-N`/`skills.extra-N`.
Without `--note` it prints the catalog. It needs no project.

Verdicts are the model's `{"steps":[...]}` answer; `course verdicts` keeps the
strongest claim per step, normalises excerpt headers, downgrades an ungrounded
claim to absent, and derives covered/partial/missing/decision plus inserts and
reasons. `classify-map --verdicts` takes a map of item id to that answer, e.g.
`{"skills.template":{"steps":[...]}}`.

`course classify` runs the first-pass transcript classification from one item's
evidence (spoken? demonstrated? clear delivery?), applies the step verdicts,
then folds in a visual verdict and prints the final classification with flags,
delivery, steps and reasons.

`course map-prompts` splits one shoot's transcript at segment boundaries (with
overlap) and prints the outline-mapping prompt for each chunk. The model tags
hits/signals only; it never writes the report.

`course merge-hits` validates the per-chunk answers: known item ids, real
quotes, strong-keyword grounding, plausible/absolute times (chunk-relative
times shift once when unambiguous), crew directions marked `pickup-signal`,
overlap dedupe and per-item relevance caps (`--cap`, default 8). Answers are an array of
`{"chunk":{"index","start","end"},"answer":{"hits":[...],"signals":[...]}}`;
a single object is also accepted.

The input shapes are:

```json
{"S1":[{"start":100.0,"end":105.0,"text":"Now I iron the freezer paper."}]}
```

```json
[{"shoot":"S1","start":100.0,"end":105.0,"kind":"demo","confidence":0.9,"item":"skills.template"}]
```

The transcript is a map of shoot name to timed lines; `hits` is optional and a
shared file may carry `item` to scope each hit to one outline item. Evidence is
either the per-item object (`{"hits":[...],"signals":[...]}`) or a map under
`items`/the item id. A visual file is `{"verdict":"live|static|unusable"}`.

`course steps` prints each item's expected steps (`shown`/`explained`, optional
inserts), scope notes and shooting briefs from the same note. `course excerpts`
builds bounded transcript excerpts around the strongest hits plus step-keyword
windows, then prints the per-item prompt for the step judge. It needs no
project.

`--frames` names a `nile frames` output directory (repeatable). A camera is
dead when every sampled frame is near-black. `inventory` prints JSON and may
write nile's analysis state/cache when it samples audio; it writes no expert
artifacts. `plan` writes `inventory.json`, `coverage.json`, `pickups.json`,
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

Use `--part N` (1-based) when a mic group has more than one part. Transcripts
go through `analysis.add`, nile's analysis state; the project revision does
not move.

## Boundaries

This phase does no edits, intents or rendering. The planner is deterministic:
the same inventory and transcripts produce the same artifacts. Read
`report.md` first; `pickups.json` is the machine form.
