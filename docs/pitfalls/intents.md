# Intents and approval

Read before touching `crates/nle-core/src/intent.rs` or the `intent.*` wire
methods.

- **Intents are nile state, not project state.** They live under
  `.nile/<stem>/intents/<id>.json` with `.next-id` as the high-water mark (ids
  are never recycled). Propose/approve/reject/skip never bump the project
  revision or history; only `apply` writes.
- **One schema, bounded payload.** Store version 1; payload ≤1 MiB serialized,
  ≤256 actions per intent, artifact paths relative to the expert workspace and
  free of `..`. Validate on load.
- **Sequence first, then actions.** `IntentSequence::Create|Derive` runs before
  the action batch; the resulting sequence is the batch target, and the whole
  apply is one CAS/undo step. Sequence operations stay out of the `Action`
  catalog.
- **Apply needs approval or a skip.** A new intent is `Proposed`; `approve`
  accepts only `Actor::Human`; `skip` accepts a human when the policy allows
  it, or a matching `Actor::Policy(id)` whose policy exists and names the same
  expert. An `Agent` may propose only. `apply` refuses while neither is true.
- **Approval policy** is `.nile/<stem>/approval.json` (version 1):
  `default_required`, `skip_by` (`human`/`policy`) and named policies. No file
  means: required, both skip actors allowed, no named policies.
- **Trust model.** Approve/skip carry a `by` claim; this is a single-user
  workflow gate, not an authenticated sandbox. MCP exposes intent list/get
  only, never approve/skip.
- **Provenance** is the only expert identity nile sees: the proposing actor is
  `Agent("<name>/<version>")`; applying records the acting actor in history.
