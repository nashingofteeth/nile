kind: ticket
status: done
area: intents
branch: feat/expert-run
parent:
blocked-by:

# Expert runs apply directly and leave rendering to nile

## Context
The expert workflow was shaped around a human pre-apply approval gate and
expert-owned render delivery: agents had to loop propose -> approve -> deliver
per clip, re-propose after each CAS bump, and wait for MP4 renders before the
human saw the timeline. The actual flow is: an agent invokes an expert from the
human's instructions, the expert applies derived sequences directly, the human
reviews/adjusts/leaves notes in the nile TUI, and nile renders later once the
sequence is settled. Experts are external clients around the nile protocol and
the shared kit, not an in-repo engine or render owner.

## Acceptance
- [x] An expert can propose and apply an intent without a human approval/skip
      step; `--propose-only` is the explicit stop-before-apply alternative.
- [x] `nle-expert-kit` records a run ledger (`runs/<id>.json`) with prompt,
      applied intents/sequences and revisions, and exposes a generic apply loop.
- [x] `clipgen run --project DIR --prompt TEXT [--propose-only]` drives the
      clip pipeline to applied derived sequences in one process and prints a
      JSON run summary; no render/job calls are made.
- [x] Clip expert delivery/render/report/deliverables commands and manifest
      render/job requirements are removed; sequences + expectations remain the
      expert output.
- [x] Expert manifest discovery works beside the installed binary or via env /
      explicit `--manifest`, independent of a nile source checkout.
- [x] Docs, skill and tests describe the post-review run contract; full gate
      passes.

## Plan
1. Core/protocol/kit: make intents apply directly (proposed -> applied) while
   keeping `--propose-only` as a client choice; update kit context/run ledger
   and remove render helpers and manifest render/approval defaults.
2. Clip expert: add `run` applying one or all selected candidates as derived
   sequences (refreshing the revision and rebuilding the next plan after each
   apply), with config/defaults for prep options and automatic feedback
   ingestion; add `--propose-only`.
3. Retire clip deliver/render/deliverables code and tests; keep audit/verify
   helpers only where they do not touch render jobs.
4. External packaging: resolve `expert.json` beside the binary / env /
   explicit flag; docs for installed external experts.
5. Docs/ticket close after full gate.

## Outcome

Two commits over `f370bed1` (then ticket close):

- `1bff6d6f` `feat(intents,kit): apply expert intents directly with a run ledger`
  — proposed intents apply directly with Agent provenance; `--propose-only`
  stops before apply; kit drops render/job helpers and manifest render/approval
  fields, adds `sequence.use`, `runs/<id>.json` (`RunRecord`/`RunStatus`) and
  `apply_built` (refresh/re-plan on typed CAS conflict). Docs/parity updated.
- `d8540fd2` `feat(clip): add one-command run and retire render delivery`
  — `clipgen run [--prompt TEXT] [--propose-only]` mines when prompted, walks
  every selected clip, resets to the source sequence, applies dual-aspect
  derived sequences, writes the run ledger and prints JSON. Removed
  deliver/deliverables/render-report/job code and tests; status reports runs;
  manifests drop approval/render/job requirements; manifest discovery resolves
  `--manifest`, `NILE_EXPERT_MANIFEST`, beside the executable, then repo
  fallback. New tests cover propose-only, multi-clip apply, direct contract,
  selection through run, and no job submissions.

Deviations/deferred:
- Legacy `intent approve`/`skip`/`reject` CLI/TUI/store transitions remain
  optional human-only operations (no longer gate apply); removing them would
  be a separate cleanup.
- Automatic feedback sync inside `clipgen run` is deferred; existing
  directives/corrections files still auto-load from the workspace, and the
  explicit `clipgen feedback`/`directives`/`corrections` commands remain.
- `AGENTS.md` experts rule updated with the approved plan; `PLAN.md` not
  rewritten for this slice.

Verified: full `CHECK_SKIP_INSTALL=1 scripts/check.sh` green — **3,929 passed**
(3,152 default / 777 headless), 0 failed; clippy, rustdoc, line/complexity
budgets, docs paths and wire parity green.
