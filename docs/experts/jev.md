# Jev decisions

Jev is the System One decision model behind the opt-in clip scripts. It is a
protocol *client* like any expert tooling: the scripts read files, call the
decision endpoint, and write JSON; they never spawn ffmpeg or touch a project.

The live route needs an OpenCode Go key in `OPENCODE_API_KEY`; every script
also takes `--answers FILE` to replay a checked-in fixture. The unit and
fixture tests live in `scripts/tests/` and run from `scripts/check.sh`; the
fixtures are `scripts/fixtures/jev-*.json`.

## Camera windows

`scripts/jev-camera.py --plan PLAN --frames CV --transcript JSONL --out FILE`
finds short CAM 1 spans with low face motion, asks Jev for a camera, and keeps
a window only when the work probability is at least 0.8 and the face
probability at most 0.2. `clipgen plan --camera-decisions FILE` applies the
windows after the judge and before crop planning, so the crop keys regenerate
for the chosen camera.

This is the Jev hook: a System One
decision (`jev-1.14`) can pick the camera for a low-motion face span, and the
window file carries that choice into the planner. On clip_02, a Jev decision
that pins CAM 2 over the 753.5–762.5 s confirmation window gave five-sample
67% camera / 9.2 pt crop / 11-of-13 human beats, against 46% / 13.8 / 6-of-13
without it. The live Jev route needs a valid OpenCode Go `OPENCODE_API_KEY`;
the decision file itself is plain JSON. Automatic Jev camera choice is
**experimental and not safe to default**: on all 16 approved spans the
text-only decision collapsed to CAM 2 (7/16, exactly the CAM 2 base rate;
0.2 s batched, 0.5 s isolated) and it also chose CAM 2 for the clip_01
reaction that the approved edit keeps on CAM 1. On six real cut pairs it
preferred the reference boundary 2/6. Review a generated window before
trusting it; the measured clip_02 gain came from a work-confirmation window
where CAM 2 is correct, not from general camera discrimination. `scripts/jev-camera.py --plan PLAN
--frames CV --transcript JSONL --out FILE` generates that file: it finds short
CAM 1 spans with low face motion, asks Jev for a camera, and keeps a window
only when the work probability is at least 0.8 and the face probability at
most 0.2 (`--answers` replays a fixture instead of a live call).

## Selection review

Jev was also tried as a selection reviewer on the 11-candidate deduped pool:
score each clip for standalone quality, label its technique, and take a
coverage-aware top five. It picks a coherent distinct set (prep, shaping,
assembly, stem, troubleshooting) and 25 technique terms, but approved-moment
recall stays 2/10 (sample-union ceiling 4/10) and approved-term coverage is
21/26 — inside the individual-mine range. Jev ranks quality and diversity
well, but it does not recover the approved later moments, confirming those are
one editorial sample rather than a stable target.

## Where Jev fits

**Where Jev fits.** Jev is a System One decision model: atomic, text-grounded
judgments with calibrated probabilities; code holds the decision logic. It is
not a planner and cannot judge what a camera shows from words alone. Suitable
pipeline judgments are therefore the text ones: routing feedback notes to
angle/crop/word actions, sentence-completeness and on-topic-end predicates for
candidate clips, preview/tease detection, technique labels, near-duplicate
questions, and "does moment B resolve the setup in moment A?" for composites.
Not suitable: which camera shows the action (needs the image), which cut is
better (editorial), or generating spans. Measured: routing 59 human feedback
notes to angle/crop/other is 50/59 (85%) in 0.21 s. The atomic selection
checks are stronger when each item is inline in its own question:
near-duplicate pair **6/6**, on-topic ending **7/8**, clean opening **8/8** in
0.19 s. Putting the same items in one shared state and asking per-item
questions without naming the item collapsed every task to the majority class;
the item belongs in the question. These four judgments are the Jev tasks worth
wiring into the selection post-filter and feedback triage.
`scripts/jev-filter-selection.py --selection raw.json --out filtered.json`
drops dangling openings, flags trailing endings and removes near-duplicate
candidates; `scripts/jev-route-feedback.py --show SHOW --out routed.json`
routes each feedback note to camera/crop/words with per-route probabilities.
Both call the Go decision endpoint with `OPENCODE_API_KEY` and accept
`--answers FILE` to replay a fixture. This is a genuine Jev task —
unlike the camera and cut-preference questions, which collapsed to the CAM 2
base rate and 2/6 reference agreement.
