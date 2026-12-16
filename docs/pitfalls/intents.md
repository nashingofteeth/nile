# Intents and runs

Read before touching `crates/nle-core/src/intent/mod.rs` or the `intent.*` wire
methods.

- **Intents are nile state, not project state.** They live under
  `.nile/<project-id>/intents/<id>.json` with `.next-id` as the high-water mark
  (ids are never recycled). Propose/approve/reject/skip never bump the project
  revision or history; only `apply` writes.
- **One schema, bounded work.** Store version 1; the intent's payload is
  ≤1 MiB and each work item (primary and its optional alternate) has a payload
  ≤1 MiB and ≤256 actions. Artifact paths are relative to the expert workspace
  and free of `..`; validate them on the intent, and every work item's
  payload/actions, on load.
- **Sequence first, then actions.** `IntentSequence::Create|Derive` runs before
  the action batch; the resulting sequence is the batch target and becomes
  active. The actions and expectations are grouped as one undo entry
  (`Document::apply_intent`); sequence creation is a `sequence.add`-style model
  write, not an undoable one, so undo leaves the new sequence in place.
  Separate primary and alternate work on one sequence are two entries, primary
  then alternate: undo peels the alternate first, and redo replays each in
  apply order. A single work batch with several effects is one entry. Sequence
  operations stay out of the `Action` catalog. An optional `alternate:
  IntentWork` runs a second plan/action set under the same CAS transaction
  (dual-aspect clips); the primary stays active and each sequence keeps its own
  undo stack.
- **Proposed applies directly; propose-only is a caller choice.** Expert runs
  are post-review: the agent invokes an expert from the human's instructions,
  the expert applies derived sequences directly, and the human reviews/adjusts
  in the timeline. New intents default to `Proposed` with approval not required
  and can be applied by `intent.apply`; an expert's `--propose-only` flag stops
  before calling apply. The legacy `approve`/`skip`/`reject` store transitions
  remain optional and human-only; they do not gate normal apply.
- **Apply is CAS on two tokens.** The request's `base_revision` and the
  intent's own build baseline must both equal the live revision; a mismatch is
  `-32001` naming `expected`/`actual`, and an intent-baseline mismatch also
  carries `intent` (the id a driver re-proposes). A batch run refreshes and
  rebuilds the next plan after each apply so multiple clips land without a
  stale-CAS loop. Marking the store `applied` happens after the project save
  succeeds; a store failure after that save is the documented residual (the
  project moved, the review did not) and the successful reply carries a warning
  plus the project events, leaving the stored intent in its pre-apply state for
  inspection.
- **Trust model.** Approve/skip/reject carry a `by` claim; this is a single-user
  workflow, not an authenticated sandbox. MCP exposes no approve/skip/reject/
  apply intent tool. Expert provenance is recorded from the proposing actor
  `Agent("<name>/<version>")`; the human instruction to the agent is the
  authorization, and review happens after on the timeline.
- **The panel reviews; the CLI applies.** `:intent` lists the store; the
  selected row reports the primary and alternate counts; `nile intent show`
  prints both action lists and payloads. `nile intent apply` owns a manual
  project write so a review key cannot change the timeline by accident.
