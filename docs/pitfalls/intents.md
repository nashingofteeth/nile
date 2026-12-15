# Intents and approval

Read before touching `crates/nle-core/src/intent/mod.rs` or the `intent.*` wire
methods.

- **Intents are nile state, not project state.** They live under
  `.nile/<project-id>/intents/<id>.json` with `.next-id` as the high-water mark (ids
  are never recycled). Propose/approve/reject/skip never bump the project
  revision or history; only `apply` writes.
- **One schema, bounded work.** Store version 1; the intent's payload is
  ≤1 MiB and each work item (primary and its optional alternate) has a
  payload ≤1 MiB and ≤256 actions. Artifact paths are relative to the expert
  workspace and free of `..`; validate them on the intent, and every work
  item's payload/actions, on load.
- **Sequence first, then actions.** `IntentSequence::Create|Derive` runs before
  the action batch; the resulting sequence is the batch target and becomes
  active. The actions and expectations are grouped as one undo entry
  (`Document::apply_intent`); sequence creation is a `sequence.add`-style
  model write, not an undoable one, so undo leaves the new sequence in place.
  Separate primary and alternate work on one sequence are two entries,
  primary then alternate: undo peels the alternate first, and redo replays
  each in apply order. A single work batch with several effects is one entry.
  Sequence operations stay out of the `Action` catalog. An optional
  `alternate: IntentWork` runs a second plan/action set under the same
  approval and CAS check (dual-aspect clips); the primary stays active and
  each sequence keeps its own undo stack.
- **Apply needs approval or a skip.** A new intent is `Proposed`; `approve`
  accepts only `Actor::Human`; `skip` accepts a human when the policy allows
  it, or a matching `Actor::Policy(id)` whose policy exists and names the same
  expert. An `Agent` may propose only. `apply` refuses while neither is true.
- **Apply is CAS on two tokens.** The request's `base_revision` and the
  intent's own build baseline must both equal the live revision; a mismatch is
  `-32001` naming `expected`/`actual`, and an intent-baseline mismatch also
  carries `intent` (the id a batch driver re-proposes). Marking the store `applied` happens
  after the project save succeeds; a store failure after that save is the
  documented residual (the project moved, the review did not) and the
  successful reply carries a warning plus the project events, leaving the
  stored intent in its pre-apply state for inspection.
- **Approval policy** is `.nile/<project-id>/approval.json` (version 1):
  `default_required`, `skip_by` (`human`/`policy`) and named policies. No file
  means: required, both skip actors allowed, no named policies.
- **Trust model.** Approve/skip/reject carry a `by` claim; this is a
  single-user workflow gate, not an authenticated sandbox. MCP exposes no
  approve/skip/reject/apply tool.
- **Provenance** is the only expert identity nile sees: the server builds the
  proposing actor as `Agent("<name>/<version>")` from `intent.propose`; apply
  records the acting actor in history.
- **The panel reviews; the CLI applies.** `:intent` lists and writes only the
  store (approve/skip/reject). The selected row reports the primary and
  alternate counts; `nile intent show` prints both action lists and payloads.
  `nile intent apply` owns the project write so a review key cannot change the
  timeline by accident.
