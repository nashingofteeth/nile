kind: ticket
status: done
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
- [x] F19.1: a human skip with a supplied policy id refuses an unknown or
      expert-mismatched policy instead of recording it, while a valid human
      skip with or without a configured matching policy still works; guard
      `human_skip_with_an_unconfigured_policy_is_refused` in
      `crates/nle-core/src/intent/tests.rs`.
- [x] F19.2: `FakeNile` refuses a stale `IntentPreview` baseline with the
      same typed revision conflict as the real server; guard
      `fake_preview_refuses_a_stale_baseline` in
      `crates/nle-expert-kit/tests/kit.rs`.
- [x] F19.3: `CaseStore::list` refuses symlinked and non-regular entries
      instead of skipping them; guard `case_list_refuses_a_symlinked_case_file`
      in `crates/nle-expert-kit/tests/kit.rs`.
- [x] F19.4: `docs/experts.md` lists `alternate` among the `IntentDraft`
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
- Branch `fix/audit-s19-experts`, commits `8b56b16f..HEAD`: `8b56b16f`
  (claim), `e6e95d17` (F19.1), `61e34c6d` (F19.2), `c2c1a439` (F19.3),
  `44516419` (F19.4), `04dc55cd` (cargo fmt), plus this ticket-close commit.
- F19.1: `Intent::skip` now validates a human-supplied policy id through the
  same `validate_policy_entry` helper as `Actor::Policy`, refusing unknown or
  expert-mismatched entries before mutating state or `approval.policy`; valid
  human skips with and without a matching configured policy still work.
  Rust concept: exhaustive actor match behind one fail-closed validation
  boundary. Guard:
  `intent::tests::human_skip_with_an_unconfigured_policy_is_refused`.
  `docs/pitfalls/intents.md` notes the human policy-id check.
- F19.2: `FakeNile::IntentPreview` checks the stored intent's `base_revision`
  against the fake's live revision and returns
  `RpcError::revision_conflict_for(id, baseline, live)` when stale, matching
  the real server's `-32001`. Rust concept: the in-process `Handler` seam
  enforces the same CAS invariant as the real handler. Guard:
  `kit::fake_preview_refuses_a_stale_baseline` (also proves a refreshed
  proposal previews cleanly). `docs/experts.md` records the check.
- F19.3: `CaseStore::list` uses `DirEntry::file_type()` (no symlink follow)
  and returns `StoreError::Invalid` naming the path for any non-regular entry
  instead of skipping it. Rust concept: fail-closed directory traversal
  matching `safe_target`. Guard:
  `kit::case_list_refuses_a_symlinked_case_file`.
- F19.4: `docs/experts.md` lists `alternate` with the other `IntentDraft`
  builders on an existing line, holding the 188-line budget;
  `kit_docs_list_every_intent_draft_builder` scans `intent.rs` public
  `mut self` methods and requires each name in the doc. Rust concept:
  source-scan contract test ties prose to the actual builder surface. Guard:
  `kit::kit_docs_list_every_intent_draft_builder`.
- Verification observed on the final tree: `cargo test -p nle-core --lib`
  1,142 passed, 0 failed; `cargo test -p nle-core --lib intent` 25 passed;
  `cargo test -p nle-expert-kit` 11 lib + 20 kit + 1 doctest = 32 passed;
  `cargo test -p nle-store --lib intent` 6 passed;
  `cargo test -p nile --test serve_intent --test behaviour_intent` 13 + 6 =
  19 passed; `cargo test -p clip-expert --lib --tests` 507 passed, 0 failed.
  `cargo clippy --locked --all-targets -- -D warnings`,
  `cargo clippy --locked -p nile --no-default-features --all-targets -- -D
  warnings`, `cargo fmt --all -- --check`,
  `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`,
  `scripts/line-budget.sh`, `scripts/complexity-budget.sh` (20 entries),
  `scripts/doc-budget.sh` (31 docs, 4,682 lines), `scripts/standards.sh`
  (434 rules: 408 enforced, 0 enforceable, 0 code-shape, 26 rationale),
  `scripts/standards-boundaries.sh`, `scripts/tickets.sh check`,
  `scripts/docs-paths.sh` and `git diff --check` all passed.
- Quick gate (`scripts/check.sh --quick`): not run (left to primary per the
  slice instructions).
