kind: ticket
status: done
area: protocol
branch: feat/action-batch-cli
parent:
blocked-by:

# Make action batches as easy to apply as editing nile.json

## Context

While updating the Kumquat project, an agent needed one atomic edit that
split a clip into three source-range pieces, replaced a timeline gap with a
clip, extended video and audio heads, replaced every crop effect with a newly
computed keyed crop, and retargeted an annotation anchor. The action catalog
covers the individual moves, and the protocol already exposes
`action.preview` / `action.apply` (batch, CAS on `base_revision`, one undo
step, `project_changed` events) plus MCP `action_preview`/`action_apply` and
`project.show` (`nile show --json`). There is no CLI entry point for a batch,
and composing the batch in JSON is awkward (new clip IDs are unknown until
apply, explicit paste IDs are refused, effects must be replaced by index,
and split/replace can leave annotation anchors invalid). The agent fell back
to a temporary Rust helper plus direct Python patching of `nile.json`. That
bypassed engine validation and history, required copying the history sidecar
for safety, and left the undo stack stale.

The design rule for this ticket: **any edit a human or agent can make by
editing `nile.json` must be expressible as one validated action batch through
the CLI/protocol with no more effort than editing JSON.** `nile.json` is a
read model, not an edit API. The action catalog stays the single wire DTO (no
parallel action request type); the CLI is a thin front door to the same
`Call::ActionPreview` / `Call::ActionApply` payloads and `Session` path the
protocol and MCP already use.

## Acceptance

- [x] `nile action preview` and `nile action apply` accept the protocol batch
  JSON from a file or stdin (`-`), with the same `base_revision`, `actions`
  and optional `from` fields as `action.preview` / `action.apply`, and print
  the outcome as JSON (`--json`) or a readable diff. `preview` writes nothing;
  `apply` saves once with the new revision, created clip IDs, playhead,
  warnings and outcome. Proof: CLI integration test using a temp project
  fixture (`nile action preview --file batch.json --json`,
  `nile action apply --file batch.json --json`); `nile show --json` revision
  and history depth change only on `apply`; malformed JSON, unknown action
  fields and a stale `base_revision` refuse with typed errors and leave the
  project untouched.
- [x] A batch can target clips created earlier in the same batch without
  guessing IDs: either explicit validated IDs are accepted on insertion
  actions (unused within the sequence, advancing `next_clip_id`) or a
  batch-local ref resolves to the created clip ID. Proof: one batch splits or
  pastes a clip and then applies `AddEffect`/replacement to that newly created
  clip; `cargo test -p nle-core action` plus a CLI apply test prove preview
  and apply agree and a duplicate/invalid ID is refused.
- [x] A semantic range/timeline replacement action (working name
  `ReplaceRange { track, start, end, segments }`) replaces an interval with
  explicit clips/gaps/effects through `run_action`, preserving engine
  clamping, frame grid, ripple/sync, anchor/playhead behavior and one history
  entry. Effect replacement on an existing clip is expressible declaratively
  with full keyed `Crop` effects (existing `AddEffect { index }` is the wire
  path, with a documented JSON form or a clearer `SetEffects` alias).
  Proof: `cargo test -p nle-core action` cases for replace-range preserving a
  surviving clip ID, ripple-sync off/on tracks, clamping source tails, and
  rejecting invalid crop keys before any mutation.
- [x] Annotation anchors are not silently left dangling: applying a batch
  that splits/replaces a clip either updates expectation anchors explicitly
  via a catalog action (e.g. `AnnotationRetarget` for timeline clip/source
  anchors) or refuses atomically with the annotation ID and offending
  source/time before saving. Proof: `cargo test -p nle-core action` and a CLI
  test where a split shortens a clip, the first apply without retarget is
  refused with annotation `#23`, and the batch with retarget applies cleanly
  and loads through `Project::load`.
- [x] One CLI apply equals one normal undo step and one saved project +
  history write, with no manual `.nile` sidecar copying. `nile history
  --sequence ID` shows one done entry; `nile intent`/TUI/serve reload from the
  foreign write (or receive the action event when connected) and undo restores
  the pre-batch project exactly, including annotations, effects and audio.
  Proof: `cargo test -p nile` action/CLI history tests and
  `cargo test -p clip-expert`-style fixture using a temp project; TUI
  `watch_foreign` test; serve `action.apply` test where a live session exists.
- [x] Live co-work is safe: when a server/TUI session owns the project, the
  CLI routes the batch through that live session (`Session::open` / RPC), not
  an independent file write; otherwise it uses the guarded local
  `Document`/`Histories` path with `WriteGuard` and refuses a stale snapshot
  with a clear retry error. Proof: serve test applying a CLI batch while the
  server owns the socket and asserting one `project_changed` event; local
  test racing a second writer and asserting refusal without clobbering.
- [x] The full Kumquat-style batch is reproducible from one synthetic temp
  fixture file (no sample-specific paths): split a two-shot into three source
  pieces (CAM3/CAM1/CAM2), replace a gap with CAM1, extend video+audio heads,
  append `ReplaceRange` with keyed `Crop` effects on every piece, retarget the
  expectation anchor, preview (no write), apply (one revision/history entry),
  reload and verify totals, then undo and compare the project JSON
  byte-for-byte with the pre-apply snapshot. Proof: new
  `tests/behaviour_action_batch.rs` (or CLI integration test) plus the exact
  argv documented in the ticket outcome.
- [x] Discoverability: `nile action catalog --json` (or schema) emits one
  canonical wire example per action slot from `Action::sample_actions()`, the
  MCP action schema/docs point at it, and docs update
  `docs/pitfalls/protocol.md` and `docs/cli.md` with the workflow
  `nile show --json` → prepare batch → `nile action preview` →
  `nile action apply` → undo. Proof: action catalog parity test
  (`sample_actions().len() == SLOTS`) and docs gate.

## Plan

### Slice 1 — CLI action batch front door

Add `nile action preview|apply` under `crates/nle-cli/src/cmd/action.rs` with
clap args for `--file PATH|-`, `--json`, optional `--from TIME`, and an
optional `--revision N` override (default: read the live revision). Parse the
same wire request shape as `Call::ActionPreview` / `Call::ActionApply` — the
action catalog remains the only action DTO. Reuse `Session::open` when a live
server accepts the socket, otherwise `Session::load` + `WriteGuard` /
`Histories` (the same `Session::apply_actions` path the server uses). Print
the protocol `Outcome`/`Preview` (diff, warnings, revision, created IDs,
playhead) in human or JSON form. No direct `nile.json` load/save in this
command beyond `Session`.

Rust concept to teach: one catalog enum + one executor; the CLI/server/MCP
are transports over the same decide-and-apply path, so history, validation
and playhead anchoring cannot diverge by front-end.

### Slice 2 — Batch ergonomics and semantic actions

Extend the catalog in the smallest way that makes ID chaining unnecessary or
deterministic: add optional validated explicit clip IDs on insertion (or a
batch-local ref resolution in `Session::apply_actions` that rewrites refs to
IDs before each action; pick explicit IDs only if it keeps the wire DTO
unchanged and `next_clip_id`/uniqueness validations clean). Add
`Action::ReplaceRange` that swaps a timeline interval for explicit segments
through the normal edit path (clamp, frame grid, sync ripple, origin/key
rebasing, existing ID preservation where possible, fresh IDs otherwise). If
range replacement splits/changes clip source spans, add an explicit
annotation-anchor retarget action rather than guessing; run full project
validation (including annotation anchors) on the preview/apply clone before
writing. Keep non-positive/out-of-range cases typed `EditError`s and make the
whole batch atomic (a failure leaves the project and history unchanged).

Document/prefer the existing `AddEffect { index: Some(0) }` replacement path
for replacing a clip's effect stack with a keyed `Crop` effect carrying
`keys` and optional `origin`; if the name remains confusing, add a thin
`SetEffects` action alias rather than a second effect model (one effect of
each kind per clip, keyed crop semantics unchanged).

### Slice 3 — Co-work and discoverability

Make the CLI prefer the live session/server when one exists and keep the
local guarded path as fallback; ensure TUI/serve reload/events observe one
clean change and never race an independent writer. Add
`nile action catalog [--json]` emitting canonical examples from the action
table, document the read/preview/apply/undo loop and rational time / 0-based
track / clip-id conventions in `docs/cli.md` and
`docs/pitfalls/protocol.md`, and add the end-to-end synthetic fixture test
listed above.

### Risks / decisions to settle during implementation

- Explicit client clip IDs vs batch-local refs: explicit IDs are simpler for
  JSON authors but must not collide with generated IDs, sequence-local IDs or
  `next_clip_id`; a ref resolver is safer but adds syntax. Prove the chosen
  shape with the split-then-effect batch test and keep the same contract in
  CLI, MCP and protocol.
- `ReplaceRange` must honor track sync (`apply_synced`), blend/transition
  edges and annotation anchors; if a range touches a blend or keyed effect,
  route through the existing split/trim helpers rather than rebuilding clips
  by hand. Any restriction must be a typed refusal before mutation.
- Raw `nile.json` writes remain possible on the filesystem; this ticket does
  not add a lock against them, but the CLI/protocol path should remove the
  incentive by covering every operation the Kumquat update needed.

### Settled shape during implementation

- Batch-local refs are avoided: explicit nonzero clip/transition/text ids are
  accepted on insertion payloads (`Paste.segment`, `ReplaceRange.segments`),
  validated against the sequence (unused, unique, not `u32::MAX`), and the
  batch cursor skips them; `0` keeps the auto-assign sentinel.
- `ReplaceRange` uses the normal edit helpers (remove span then insert
  segments on a simulated clone, then one replace-track batch through
  `apply_synced`) so clamping, split IDs, blend edges and sync ripples come
  from the engine rather than a second implementation.
- `AnnotationRetarget` is a catalog action (`{id, anchor}`); action batches
  defer annotation dropping until the end, so a retarget can follow a
  destructive edit and a missing retarget refuses atomically with the
  annotation id and source/time from `Project::validate` (nested group undo/
  redo validates once after all child substitutions).
- `nile action preview|apply` parses the same `{base_revision, actions, from?}`
  payload; `--revision`/`--from` override; it opens the live socket via
  `Session::open` when possible and otherwise uses the guarded direct session.
  `nile action catalog --json` emits `Action::sample_actions()`.

## Outcome

Landed on branch `feat/action-batch-cli` in commits `61678597` (core action
model), `afddcf7d` (CLI/protocol/MCP front-ends + parity snapshots),
`91db78c1` (Kumquat-style integration test + docs), `59f5ba21` (complexity-
budget refactors), and `7f0a45c9` (review fixes), plus this ticket close.

- `nile action preview|apply --file FILE|- [--json] [--from TIME]
  [--revision N]` parses `{base_revision?, actions, from?}` (`base_revision`
  defaults to the live revision, `--revision`/`--from` override), prints the
  protocol `Outcome` (revision, depth, desc, changed, rational playhead,
  diff, warnings, created ids, anchor) as JSON or a readable diff. Preview
  writes nothing; apply saves one project + history write after the
  `WriteGuard` stale check, routes through `Session::open` when a live
  server/TUI socket accepts, and falls back to the guarded local session.
- Explicit nonzero clip/transition/text ids are accepted on `Paste.segment`
  and `ReplaceRange.segments` when unused in the active sequence, unique in
  the payload, and not `u32::MAX` (`0` keeps auto-assign); duplicate/reserved
  ids refuse atomically. Explicit ids advance the id cursor, so one batch can
  paste clip `42` and add an effect to clip `42`.
- `Action::ReplaceRange { track, start, end, segments }` (CLI
  `replace-range --at A --to B --segments JSON [--track N]`) runs through the
  existing remove/insert helpers on a clone and one synced replace-track
  batch, preserving surviving ids, clamping source tails, rippling only sync
  tracks, rejecting invalid effects before mutation, and recording one undo
  entry with the playhead at `start`.
- `Action::AnnotationRetarget { id, anchor }` (CLI
  `annotation retarget ID --anchor JSON`) is a catalog action. Action batches
  defer annotation dropping until the end and refuse dangling timeline
  anchors with the annotation id and offending clip/source time unless the
  same batch retargets them; grouped undo/redo validates once after all
  child substitutions.
- `nile action catalog --json` emits `nle_core::action::sample_actions()`;
  `nile show --json` → prepare batch → `nile action preview` → `nile action
  apply` → `nile undo` is documented in `docs/cli.md` and
  `docs/pitfalls/protocol.md`, and the MCP action schema points at the
  catalog.
- Review fixes: `ReplaceRange` plans sync spans from a clamped copy (live
  clamp warnings still reach the outcome), reserves explicit payload ids
  before split ids are allocated and refuses ranges overlapping existing
  transitions; direct batch yanks mark register ownership; standalone
  `nile replace-range` anchors undo at its start; transition-side effects are
  validated before mutation; preview opens read-only, reads a legacy history
  sidecar without migrating it (so preview and apply agree), and a
  past-SUN_LEN socket path falls back to the guarded local session; retarget
  ordering and single-element protocol annotation deferral are documented and
  pinned.
- Proof: `cargo test -p nle-core --lib action::tests::run::replace`,
  `cargo test -p nile --test behaviour_action_batch`, and
  `cargo test -p nile --test serve_apply_shape`. The synthetic fixture argv:
  `nile --project p.json action preview --file batch.json --json` then
  `nile --project p.json action apply --file batch.json --json`, reload with
  `nile --project p.json show --json` / `history --json`, and restore with
  `nile --project p.json undo` (the test compares the model JSON byte-for-byte
  after undo, ignoring only the monotonic revision/session playhead/manual
  edit count).
- Deviation: a multi-action batch still bumps the model revision once per
  child action (the existing protocol contract; existing tests pin it), while
  history is one grouped entry and one save. A `ReplaceRange` payload may
  reuse an id freed by its own removed range (validated after span removal);
  ids still live elsewhere or duplicated in the payload refuse. Ordinary CLI
  edits and the TUI keep auto-reanchor/drop-with-warning; only the action-
  batch path defers and refuses.
