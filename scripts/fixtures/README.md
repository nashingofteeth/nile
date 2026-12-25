# Fixtures

Checked-in expectations and gate fixtures live here. `benchmark.json` is a
**gate fixture**: `scripts/benchmark.py` reads it, `crates/nle-cli/tests/benchmark.rs`
runs the real script on it, and `scripts/tests/test_benchmark.py` checks its
shape. It is required for `scripts/check.sh` and CI.

The remaining reference QA fixtures pin optional real-material checks. Normal
runs (`scripts/course-parity.py`, `scripts/clip-speaker-media.py`) never
execute the reference JS; only regeneration does, with a local clipgen
checkout.

The values were recorded at `clipgen@212d1c6` (the `reference` field). Bump it
when the reference moves, and bump `version` if the shape changes.

## `course-steps.json`

Inputs: `<clipgen>/analysis/felt-foundations/outline.json`.

```sh
node --input-type=module -e '
import fs from "node:fs";
import { pathToFileURL } from "node:url";
const base = "/path/to/clip-generator";
const {stepsFor, scopeFor, briefFor, insertReasonFor} = await import(
  pathToFileURL(base + "/clipgen/lib/course/steps.js").href
);
const outline = JSON.parse(
  fs.readFileSync(base + "/analysis/felt-foundations/outline.json", "utf8")
);
const cases = outline.items.map((item) => ({
  id: item.id,
  steps: stepsFor(item),
  scope: scopeFor(item),
  brief: briefFor(item.id, item),
  insertReason: insertReasonFor(item.id, item),
}));
fs.writeFileSync(
  "scripts/fixtures/course-steps.json",
  JSON.stringify({version: 1, reference: "clipgen@212d1c6", cases}, null, 2) + "\n"
);
'
```

## `course-audio.json`

Inputs: the reference `coverage.json` and `verify.json` (audio seconds).

```sh
node --input-type=module -e '
import fs from "node:fs";
import { pathToFileURL } from "node:url";
const base = "/path/to/clip-generator";
const analysis = base + "/analysis/felt-foundations";
const {groupClipEvents, clipEventsInTakes, clipVerdict} = await import(
  pathToFileURL(base + "/clipgen/lib/course/inventory.js").href
);
const coverage = JSON.parse(fs.readFileSync(analysis + "/coverage.json", "utf8"));
const verify = JSON.parse(fs.readFileSync(analysis + "/verify.json", "utf8"));
const cases = {};
for (const [shoot, entry] of Object.entries(verify.audio || {})) {
  const seconds = entry.seconds || [];
  const takes = Object.values(coverage.items ?? {}).flatMap((x) => [
    ...(x.hits ?? [])
      .filter((h) => h.shoot === shoot && (h.kind === "teach" || h.kind === "demo"))
      .map((h) => ({item: x.id, title: x.title, start: h.start, end: h.end})),
    ...(x.stepResult?.evidence ?? [])
      .filter((s) => s.shoot === shoot)
      .map((s) => ({item: x.id, title: x.title, start: s.start, end: s.end ?? s.start + 10})),
  ]);
  const events = groupClipEvents(seconds);
  const inTakeEvents = clipEventsInTakes(events, takes);
  cases[shoot] = {events, inTakeEvents, clipping: clipVerdict(events, inTakeEvents)};
}
fs.writeFileSync(
  "scripts/fixtures/course-audio.json",
  JSON.stringify({version: 1, reference: "clipgen@212d1c6", cases}, null, 2) + "\n"
);
'
```

## `clip-speaker-map.json`

Recorded from a verified show run: nile's `clipgen speakers`
map/confidence after confirming the same sampled rows with clipgen's
`speakerSideMap`. The key is the media basename, clip, extraction rate, stride
and the diarization SHA-256:

```sh
shasum -a 256 "$SHOW/.clipgen/diarization.jsonl"
```

Regenerate by running `scripts/clip-speaker-media.py` with explicit
`CLIP_FACE_MODEL`/`CLIP_PYTHON`, checking nile's map against the reference
`speakerSideMap` for the same rows, then copying the map/confidence and the
new `turns_sha256` into the case. A different stride/fps or changed diarization
reports the harness run as unverified (exit 2 unless `--allow-skip`).

## Real-media harnesses are opt-in

`scripts/course-parity.py`, `scripts/course-real-media.py`,
`scripts/clip-parity.py` and `scripts/clip-speaker-media.py` read real
material. They are never part of `scripts/check.sh` or CI; CI downloads only
ffmpeg, never shoot media or a clipgen checkout. Run them by hand with the
environment each harness documents (`CLIPGEN`, `CLIPGEN_ANALYSIS`,
`COURSE_MEDIA`, `CLIP_MEDIA`, `CLIP_FACE_MODEL`/`CLIP_PYTHON`, …); a missing
input exits 2 unless `--allow-skip` is passed. The checked-in JSON here is the
versioned expectation, not the media itself.

## Validate

```sh
CLIPGEN=~/clip-generator python3 scripts/course-parity.py --no-build
CLIP_FACE_MODEL=~/clip-generator/sidecars/models/face_detection_yunet_2023mar.onnx \
  CLIP_PYTHON=~/clip-generator/.venv/bin/python \
  ./scripts/clip-speaker-media.py --no-build
```

The reference QA fixtures (everything except `benchmark.json`) are optional
QA and not part of `scripts/check.sh`; only `benchmark.json` is gated.
