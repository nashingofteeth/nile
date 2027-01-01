kind: ticket
status: active
area: tooling
branch: fix/audit-s19-experts
parent:
blocked-by:

# Fix S19 expert-kit, intent policy and docs findings

## Context
The S19 audit of experts, intents and the expert kit found four issues:
F19.1 `Intent::skip` accepts a `Human` actor with a caller-supplied policy id
and records it in `approval.policy` without checking that the policy exists or
names the intent's expert, while only `Actor::Policy` runs the configured-policy
check; F19.2 `FakeNile::IntentPreview` returns a preview for any stored intent
without checking its baseline against the fake's revision, although the real
server refuses stale previews with `-32001`; F19.3 `CaseStore::list` silently
skips symlinked or non-regular entries under `cases/`, so a symlinked case
disappears instead of surfacing the unsafe entry that `get`/`add`/`update`
refuse through `safe_target`; and F19.4 `docs/experts.md` omits the public
`IntentDraft::alternate(work)` builder from its builder list.

## Acceptance
- [ ] F19.1: a human skip with a supplied policy id refuses an unknown or
      expert-mismatched policy instead of recording it, while a valid human
      skip with or without a configured matching policy still works; guard
      `human_skip_with_an_unconfigured_policy_is_refused` in
      `crates/nle-core/src/intent/tests.rs`.
- [ ] F19.2: `FakeNile` refuses a stale `IntentPreview` baseline with the
      same typed revision conflict as the real server; guard
      `fake_preview_refuses_a_stale_baseline` in
      `crates/nle-expert-kit/tests/kit.rs`.
- [ ] F19.3: `CaseStore::list` refuses symlinked and non-regular entries
      instead of skipping them; guard `case_list_refuses_a_symlinked_case_file`
      in `crates/nle-expert-kit/tests/kit.rs`.
- [ ] F19.4: `docs/experts.md` lists `alternate` among the `IntentDraft`
      builders without growing past its doc budget, with scan guard
      `kit_docs_list_every_intent_draft_builder` in
      `crates/nle-expert-kit/tests/kit.rs`.

## Plan
- Move the policy-entry lookup for `Intent::skip` into one shared validation
  path used by both `Actor::Policy` and a `Human` skip that supplies a policy
  id; validate before mutating the intent so a refused skip leaves state and
  `approval.policy` untouched. Rust concept: exhaustive actor match plus one
  fail-closed validation boundary so an unconfigured id cannot enter stored
  approval state.
- Mirror the server's preview baseline check in `FakeNile::IntentPreview`,
  returning `RpcError::revision_conflict_for(id, baseline, live)` before
  building a preview. Rust concept: the in-process `Handler` seam enforces the
  same CAS invariant as the real handler instead of returning a success shape
  the server would refuse.
- In `CaseStore::list`, treat `DirEntry::file_type()` as authoritative (it does
  not follow symlinks) and return `StoreError::Invalid` naming any non-regular
  entry rather than skipping it. Rust concept: fail-closed directory traversal
  matching `safe_target`, so a symlink cannot be silently hidden from the list.
- Add `alternate` to the `docs/experts.md` builder list on an existing line to
  hold the 188-line ceiling, and scan `intent.rs` public `mut self` methods in
  the kit test so any future public builder missing from the doc fails the
  test. Rust concept: source-scan contract test keeps documentation tied to the
  actual builder surface.

## Outcome
Pending.
