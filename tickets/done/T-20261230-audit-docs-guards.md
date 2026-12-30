kind: ticket
status: done
area: docs
branch: fix/audit-docs-guards
parent:
blocked-by:

# Drift, coverage and guard fixes from the 2026-12-30 audit

## Context
The 2026-12-30 audit reported documentation drift (README/PLAN/pitfalls/history,
session boundary, experts and protocol comments), stale standards guard
citations, a shared-parser flag scan that skipped `parse/linked.rs`, a parity
script that did not run CLI/`:cmd` grammar parity, a boundary guard that checked
`run_ffmpeg` only by whole-file markers, and missing hostile edge coverage for
sub-frame durations, zero-byte media, absurd fps, non-UTF-8 paths, id-vs-index
delete and positive playhead handling.

## Acceptance
- [x] Drift fixes in README, PLAN, docs/pitfalls/{text,render-report,annotations,playhead,protocol,otio}, docs/history, docs/experts and expert/protocol/crop/session comments match current behavior.
- [x] Standards registry cites actual guards for AGENTS.11, AGENTS.28, AGENTS.33, annotations.035 and sequences.024; maintenance contract tests cover registry totals and key doc claims.
- [x] Parser flag scan includes `parse/linked.rs`; `scripts/parity.sh` runs grammar and actions parity; boundary guard scans each `run_ffmpeg*` caller argv and self-tests guarded/unguarded callers.
- [x] Hostile coverage adds sub-frame CLI durations, zero-byte detect/EDL, absurd fps OTIO/ATEM/frames, non-UTF-8 still/default, and id-vs-index delete after split (positive overflowing playhead guard lives with load-invariants).
- [x] Focused tests/guard checks and quick gate pass; docs/PLAN/ticket current.

## Outcome
- Branch `fix/audit-docs-guards`, commit range `f36650d9..HEAD` (implementation `26a64a90`; review follow-ups `43516a4d`, `11a354f0`, `f5d2f57d`, `67e010ed`, `531cb724`, `92024239`, `3fe24802`, `7297879e`; line-budget split `cb5f9c2b`).
- README speed `<ID> <PERCENT>`, perception cache tree, legacy history copy-on-save wording and text extend refusal corrected; PLAN standards total corrected.
- Pitfall/drift comments updated across text, render-report, otio, playhead, protocol, history, annotations, experts, clip reports, expert-kit/protocol intent wording, crop rebase, jobs render and schedule argv path guards.
- `docs/standards.toml` citations fixed; maintenance contract tests assert citations, PLAN totals against `scripts/standards.sh --report`, README cache tree/refusals, render worktree policy and text validation wording; expert-kit/protocol doc tests pin direct-apply wording.
- `crates/nle-cli/src/tests/grammar/flags.rs` scans `parse/linked.rs`; `scripts/parity.sh` runs `tests::grammar` and `tests::actions`; `scripts/standards-boundaries.sh` scans each generic `run_ffmpeg*` caller with bash self-tests.
- `hostile_audit_coverage.rs` covers sub-frame CLI durations, zero-byte detect/EDL, absurd fps OTIO/ATEM/frames, non-UTF-8 still/default, and delete-by-id after split.
- Review follow-up (`43516a4d`): removed the sibling-only OTIO track-sync/link and CLI one-shot playhead claims from this branch's docs; narrowed the `run_ffmpeg*` caller guard to the actual argv expression/binding/helper with unrelated-marker self-tests; tightened absurd-fps tests to observed OTIO accept/load and ATEM/frames refusals; aligned intent direct-apply wording with doc scans; and cited `crates/nle-core/src/expect/tests/words.rs` for `PITFALLS.annotations.035`.
- Review fixes (`11a354f0`, `f5d2f57d`): `scripts/standards-boundaries.sh` tracks the effective `run_ffmpeg*` argv at the call point and rejects reassigned, cleared or `&mut`-mutated guarded bindings unless guards are re-established (bash self-tests cover each case plus guarded appends/builds); core intent model and clip expert comments match direct apply with extended `wire_intent` and clip contract comment scans; `docs/pitfalls/{annotations,render-report}.md` and `PITFALLS.annotations.035` match cover/contain/stretch geometry and synchronous/job report failure logs, pinned by maintenance contract tests.
- Quick gate (`scripts/check.sh --quick`): 4,942 passed, 0 failed, 0 ignored (before final guard/doc cleanup `7297879e`; boundary self-test/live and wire_intent passed after).
- Third review fixes (`531cb724`, `92024239`): `scripts/standards-boundaries.sh` argv dataflow is default-deny (only safe appends/reads preserve guards; unknown methods, indexed assignment/element mutation and `&mut` borrow reset it) with self-tests for `resize(0)`, `split_off` and indexed assignment; `Approval::required`, `ensure_dir_inside`, `look_sheet`, clip selection docs and annotations fit wording updated, with wire_intent, kit, clip-contract and maintenance doc scans extended. Focused tests and guards pass; quick gate (`scripts/check.sh --quick`) 4,942 passed, 0 failed, 0 ignored.
