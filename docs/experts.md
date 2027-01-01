# Experts

An expert is a toolkit over the nile protocol, not a second engine. nile owns
projects, sequences, actions, analysis, preview/export and jobs; an expert owns
taste, workflow and its own state under `experts/<name>/`.

The flow is post-review:

```text
agent invokes an expert from the human's instructions
  -> expert plans and applies derived sequences directly (or --propose-only)
  -> human reviews the timeline in nile's TUI, adjusts and leaves notes
  -> nile renders/exports once the sequence is settled
```

Experts never own rendering: no job submission, no MP4 deliverables and no
render reports. A run applies intents directly; `--propose-only` is the explicit
alternative that stops after proposing them.

The shared crate is `crates/nle-expert-kit`: it owns the manifest, the
connected context, intent drafts, the run ledger, and the artifact/case stores.
This note pins the manifest contract, the kit API and how a standalone expert
can live outside the nile source tree.

## `expert.json`

Schema `nile.expert/1`. `nile` never reads it; the kit validates it before the
expert starts and refuses a capability mismatch.

```json
{
  "schema": "nile.expert/1",
  "name": "clip",
  "version": "0.1.0",
  "description": "Social clip selection, angle/crop, feedback and applied sequences",
  "entrypoints": { "cli": "clipgen", "skill": "skill/SKILL.md" },
  "protocol": {
    "min": 5,
    "requires": [
      "project.show", "sequence.*", "intent.*", "analysis.*", "undo"
    ]
  },
  "permissions": {
    "project": "read-write",
    "analysis": "read-write",
    "network": ["opencode"],
    "state": "experts/clip"
  },
  "inputs": ["brief", "project", "constraints", "taste"],
  "outputs": ["intents", "cases", "runs", "artifacts", "certifications"],
  "models": { "miner": "configured", "judge": "configured" },
  "acceptance": ["fixtures/show.edl", "experts/clip/fixtures/transcript.json", "experts/clip/tests/certify.rs"],
  "tests": ["cargo test -p clip-expert"]
}
```

`network` names the external model transport (`opencode run`), not a provider;
fixture and offline runs still work. `requires` accepts exact methods or a
`<prefix>.*` wildcard. `state` must be `experts/<name>` or a subdirectory of
it, and stay relative; `entrypoints.skill` must be a relative path without
`..`. There are no `render` permissions or `approval` defaults: experts apply
their own proposed intents and nile owns rendering. `protocol.min` is checked
against the server's `hello.protocol`, and every `requires` entry against
`hello.methods`.

A missing method is almost always an old `nile` binary. The refusal names the
missing method and says to install the current nile or set `NILE_BIN` to it,
so a stale `PATH` entry does not read as an expert bug.

## Standalone experts

An expert is any executable that speaks the nile protocol and optionally links
`nle-expert-kit`; it does not need to live in the nile repository. The binary
can be installed beside its `expert.json` and skill in any prefix.

Manifest discovery is the expert's job (the kit never assumes a source tree):
an explicit `--manifest FILE` wins, then `NILE_EXPERT_MANIFEST`, then
`expert.json` beside the running executable, then a project-local fallback.
Expert state remains project-scoped through the manifest's
`permissions.state` (for example `<project>/experts/clip/`). The in-repo
`experts/clip` is the reference implementation and acceptance fixture, not a
runtime dependency.

Keep nile tool-only: nile does not discover or dispatch experts. The shared
kit owns the repeated client contract; each expert owns its domain planner and
config.

## Kit API

`nle-expert-kit` is the client side of the contract. It owns no engine and
adds no concepts to `nle-core`; it wraps the typed protocol client, the run
ledger and the expert's own state directory.

```rust
use nle_expert_kit::{ExpertContext, Manifest, begin_run};

let manifest = Manifest::load("expert.json".as_ref())?;
let mut context = ExpertContext::spawn_stdio(manifest, "/show")?;
let mut run = begin_run(&context, "pick five social clips", Some(1))?;

let draft = context.draft(1, "Cut the opener").brief("keep the best take");
let intent = context.propose(draft)?; // intent.propose
let applied = context.apply_intent(intent.id)?; // applies directly
run.finish(nle_expert_kit::RunStatus::Applied, context.revision())?;
```

### Context

`ExpertContext::connect(manifest, project_root, reader, writer)` wraps an
existing connection; `spawn_stdio` always starts `nile serve --stdio` in the
project root (`NILE_BIN` overrides the binary) and kills it on drop. The child
takes `serve.lock`, so it fails rather than discovering a live socket or waiting
for a standalone TUI; to attach to a live `nile serve` socket, open that
connection and use `connect` (the kit does not discover sockets or wait on the lock).
`from_handler` is the in-process test seam. Construction validates the manifest,
canonicalizes the project root, performs `hello`, and refuses a protocol or method mismatch before creating the expert workspace/cases (a spawned server may already have opened its own project state).

The context records `Actor::Agent("<name>/<version>")` as the only provenance
nile sees, tracks the model revision, and exposes `refresh()`/`hello()` to
re-read `hello` after a conflict. `apply_intent` advances the tracked revision
from the reply; `undo` does the same. `use_sequence` switches the active edit
scope for batch runs that must return to their source sequence between plans.

Reads the expert needs beside the intents: `show` (`project.show`), `sequences`
(`sequence.list`), `use_sequence` (`sequence.use`) and `media` (`media.list`).
Analysis state is `add_transcript`, `analysis`, `analysis_record` and
`transcripts`; bounded perception is `look_sheet`, `listen_transcript`,
`listen_levels`, `expectation_catalog` and `expectation_check`. There are no
job/render or annotation-check wrappers: rendering belongs to nile. `spawn_stdio_with` takes an explicit `nile` program so a test can point at the workspace binary without mutating `NILE_BIN`.

### Intents and runs

`draft(sequence, title)` starts an `IntentDraft` at the current revision;
`brief`, `scope`, `sequence_plan`, `payload`, `actions`/`action`,
`expectations`/`expectation`, `alternate`, `artifacts`/`artifact`, and `base_revision` fill
it in. `propose` adds the manifest identity and calls `intent.propose`.
`intents`, `intent`, `preview_intent`, and `apply_intent` are the rest of the
expert-facing surface. A proposed intent applies directly; `--propose-only` is
a caller choice to stop before `apply_intent`.

`apply_built(context, build)` is the generic batch helper: it refreshes,
calls `build` with the live context, proposes and applies, and retries on a
typed revision conflict (re-planning against the new revision).

`begin_run(context, prompt, source_sequence)` writes `runs/<id>.json` (`nile.expert-run/1`)
with prompt, expert identity, base/final revision, status (`running`, `applied`, `proposed`, `failed`),
`RunOutput` rows (label, intent id, optional sequence id, state, opaque `data`) and `RunEvidence` reviewed bundles.
Run ids reserve from `runs/.next-id` under `runs/.lock`, never recycle, and concurrent starts cannot collide;
`Run::finish` updates the record. `CertificationReport` (`nile.expert-certification/1`) validates stages/evidence/run/failure,
and `save_certification`/`load_certification` persist reports under `certifications/<run id>.json`.

### Artifacts

`ArtifactStore` is rooted at the expert workspace. `put(name, path, bytes)`
writes through one temp-file rename and returns an `ArtifactRef` with the
relative path, byte count, and a stable FNV-1a 64 fingerprint (16 hex digits).
`read` and `verify` use the same checks. Paths must stay relative, may not
contain `..`, and may not escape through a symlinked directory or final file.
`ensure_dir_inside(root, dir)` is the shared parent-creation rule.

### Cases

`CaseStore` keeps one JSON file per case under `<workspace>/cases/`:

```text
{id, title, state, data, created, updated}
```

`state` is `open`, `addressed`, `unresolved` or `dismissed`; `data` is opaque
expert JSON. `list` is sorted by id and refuses non-regular entries; `add` refuses an existing id and assigns
timestamps; `update` preserves the creation time. Case ids are letters,
digits, `-` and `_`, so the registry uses the same path and atomic-write
rules as artifacts.

### FakeNile

`FakeNile` is an in-process `Handler` with a small intent store and a
revision. It enforces the same two-token CAS and stale-preview check, and applying a proposed intent
works directly. Clones share state, so a test can keep a handle to bump the
revision while the context owns another.

## Notes

- `docs/experts/clip.md` — selection, angles/crop, feedback cases,
  preflight, audio and the `clipgen inspect`/`run`/`certify` commands.
- `docs/experts/course.md` — the read-only production case.
- `docs/experts/jev.md` — the camera/selection/feedback scripts.
- `docs/transcribe.md` — the transcription and diarization sidecars.
