# Clip expert

The clip expert turns a show transcript into reviewable social clips **applied
as derived sequences in the nile project**. The normal flow is post-review:
an agent runs `clipgen run` from the user's instruction, the expert applies
the clips, the human reviews the timeline in nile's TUI, adjusts or leaves
notes, and nile renders/exports once the sequence is settled. The expert never
renders or submits jobs.

## What it owns

- **Mining** (`clipgen select`): derive whisper-style lines from stored words,
  annotate silence, split into overlapping chunks, ask a miner (`opencode run`
  or a recorded fixture) for candidates, normalize/gate them, trim reaction
  lead-ins and optionally drop internal 1.5 s+ pauses into composite moments
  (`--drop-pauses`), optionally ask a reviewer to rank/veto, then write
  `selections/selection.json`.
- **Deterministic fallback** (`--no-selection`): pick the longest contiguous
  transcript run and pad/clamp it.
- **Feedback** (`clipgen feedback`): convert note/marker annotations into
  cases, categorise text, reopen recent cases, and mark annotation-owned cases
  addressed when resolved. `directives` and `corrections` distil the rules the
  planner and live judge read.
- **CV evidence** (`clipgen cv`): sample a pooled video window through
  `nile frames`, run `python/ml/visual_cv.py`, write per-frame rows for
  `--frames`, `subjects` and `speakers`; optionally tile a contact sheet with
  `nile sheet`.
- **Crop/angles**: portrait 9:16 canvas-space `Crop` plus fit-aware
  `Offset`/`Scale` placement; centre crop by default, subject-box product or
  motion rows can pan, diarized turns steer the face camera to seats, and
  `--angles` cuts between pooled cameras. `plan --frames/--speakers/--subjects`
  explains each choice; wrong-kind/stale products are refused.
- **Preflight**: the source sequence must have a frame rate (from a pasted
  video clip, import, or `nile sequence add NAME --fps RATE`). Refusals are
  `NoBaseRate` before propose/apply.
- **Compilation**: derive a 9:16 `cover` sequence and a source-aspect alternate
  from one dual-aspect intent. Clear the base video track, paste one selected
  window (or one per angle span) with its crop stack, compose only the
  candidate's mic audio, and attach one `cam` expectation. Every edit is a
  catalog `Action`.
- **Inspect** (`clipgen inspect --project DIR`): read-only summary of project
  revision, active sequence, video tracks, pooled media, stored transcripts
  and whether a workspace selection exists; preflights the source rate.
- **Certify** (`clipgen certify --project DIR [--prompt TEXT]`): runs the full
  acceptance loop: inspect -> propose intents carrying expectations -> review
  each `intent.preview` evidence bundle (read-only revision check, non-empty
  diff/refs, every expectation verdict pass) -> apply both aspects -> persist
  the run and certification report. A failure records the failed stage/reason
  in `certifications/<run id>.json` and exits non-zero.
- **Run** (`clipgen run --project DIR [--prompt TEXT] [--propose-only]`): the
  primary one-command entrypoint. With `--prompt` it mines candidates first
  (`--max-clips`, `--miner fixture --miner-fixture FILE`); then it walks every
  selected clip, resets the active scope to the source sequence, builds the
  dual-aspect draft at the live revision, previews the intent evidence, and
  **applies the intent directly**. A typed revision conflict refreshes and
  rebuilds before retry. `--propose-only` stops after proposing without
  applying. It writes `runs/<id>.json` (`nile.expert-run/1`) with reviewed
  evidence and prints a JSON summary with `run_path` and outputs
  (`clip_01:9x16`, `clip_01:16x9`) carrying intent and sequence ids.
- **Workspace records**: `experts/clip/` under the project stores `runs/`,
  `certifications/`, `cases/`, `selections/`, `cv/`, plans/caches. The expert
  writes nothing outside it; nile owns `nile.json` and `.nile/`.

## What it deliberately does not do

- No rendering, job submission, deliverables or render reports. Nile previews
  edits in its TUI and renders/exports after review.
- No mandatory pre-apply approval gate. `--propose-only` is the explicit
  alternative that stops before apply; legacy `nile intent approve`/`skip`
  remain optional store transitions.
- No speech-to-text, subject detection or media ingest. Transcripts come from
  `nile transcribe` or `seed`; CV runs an external Python sidecar.

## Contract details

- `plan`/`propose`/`run` read `selections/selection.json` (or `--selection
  PATH`); `run` walks every selected clip, `plan`/`propose` plan the first.
- `plan` compiles both aspects from one candidate; one intent carries the 9:16
  primary and source-aspect alternate. `run` applies it under one CAS check.
- Manifest discovery: `--manifest FILE`, then
  `NILE_EXPERT_MANIFEST`, then `expert.json` beside the installed binary, then
  a project/repo fallback. `NILE_BIN` selects the `nile` server binary.
- No feed/pre-approval queue: human review is timeline edits and marker notes
  (`m`/`:markers`) after the run. Feedback can be distilled into
  `directives.json`/`corrections.json` for the next run.

## Run on the fixture

```sh
# 1. Bootstrap the checked-in 2-cam cut (media is generated by the tests).
nile --project nile.json import-edl fixtures/show.edl --media .

# 2. Store the checked-in transcript for cam_a.
clipgen seed --project . --transcript experts/clip/fixtures/transcript.json

# 2b. Or ingest a real clipgen transcript for the asset its times belong to.
clipgen seed --project . --jsonl /show/.clipgen/transcript.jsonl --asset cam_a.mp4

# 3. One command: mine from the prompt, plan every candidate, apply sequences.
clipgen run --project . --prompt "best self-contained tips"
#    Or from an existing selection/deterministic picker:
clipgen run --project . --selection selections/selection.json
clipgen run --project . --no-selection --propose-only
#    Or prove the fixture loop with a certification report:
clipgen inspect --project .
clipgen certify --project . --no-selection --prompt "fixture acceptance"

# 4. Review/adjust/leave notes in nile's timeline.
nile --project nile.json edit

# 5. Render after the sequence is settled.
nile --project nile.json export --sequence 2 -o clip.mp4
```

Invalid transcript words (`end <= start` or outside the asset) are filtered
with a warning before `analysis.add`. `clipgen select --miner fixture
--miner-fixture FILE` replays a recorded reply set; `--no-cache` forces a fresh
model call.

`NILE_BIN` selects the server binary; without it the caller's `nile` on `PATH`
is used. A missing `hello` method names the method and suggests installing the
current nile or setting `NILE_BIN`.

## Output files

- `runs/<id>.json` — prompt, expert identity, source sequence, base/final
  revisions, status (`running`/`applied`/`proposed`/`failed`), reviewed
  evidence bundles and outputs with label, intent id, derived sequence id,
  state and clip/aspect detail.
- `certifications/<run id>.json` — `nile.expert-certification/1` report from
  `clipgen certify`: stage steps, evidence, run record reference and an
  explained failure when certification did not pass.
- `selections/selection.json` — mined candidates (previous selection backed up
  as `selection.previous.json`).
- `cases/` — feedback cases; `directives.json`/`corrections.json` — distilled
  planner rules when written.
- `nile.json` sequences — the actual reviewable output; undo each applied clip
  per sequence stack.

## Next slices

Real-media parity as an explicit gate. Automatic feedback ingestion in `run`.
