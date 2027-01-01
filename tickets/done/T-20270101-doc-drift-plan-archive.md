kind: ticket
status: done
area: docs
branch: fix/doc-drift-sweep
parent:
blocked-by:

# Clean up doc/code drift and archive landed PLAN.md backlog

## Context
Rapid iteration left several semantic drifts that the docs guards do not catch:
- `crates/nle-cli/src/main.rs:3-5` still states `M2 status: interactive editor...`,
  and its `say!` doc names `say!` instead of `println!` for the broken-pipe panic.
- The split key is now `c` (`s` opens the sequence switcher), but code comments
  and examples in `crates/nle-core/src/edit/clip/split.rs`,
  `crates/nle-core/src/action/mod.rs`, `crates/nle-core/src/edit/tests/effects.rs`,
  `README.md` and `PLAN.md` still name `s` as split.
- `docs/pitfalls/analysis.md` says `nile cache prune` removes stale products,
  contradicting the tests, README and standards registry (products are state,
  never pruned).
- `docs/pitfalls/protocol.md` names the wire method `audio-source` (actual
  `sequence.audio_source`) and the event `project_changed` (actual
  `project.changed`).
- Workspace/README version words still say `0.3.0` alongside the current schema
  (v37/history v40 when filed, v38/history v41 after the nested-sequences merge),
  while the immutable `v0.3.0` tag shipped project v32/history v35/render 15;
  SemVer policy calls for a minor bump on schema breaks.
- `PLAN.md` line 10 ("Next up") is a ~4,000-character landed changelog, and the
  open-backlog summaries still list only nested/GPU/GUI/two merge tickets
  despite many 2026-12-31/2027-01-01 open proposals.
- Stale comments remain in `crates/nle-core/src/timeline/track.rs` (single-video
  track assumption), `crates/nle-ffmpeg/src/graph/text.rs` (nonexistent `preview`
  parameter) and `docs/rust-notes.md` (`mod cmd` placement vs path imports).
- Minor: `docs/experts.md`'s example manifest omits `certifications`/the certify
  acceptance entry; README points milestone history only at `PLAN.md`.

## Acceptance
- [x] `crates/nle-cli/src/main.rs` crate-level doc reflects the current architecture
      without stale milestone status, and the `say!` doc comment accurately names
      `println!` where it explains broken-pipe panics.
- [x] Every stale split-key reference names `c`/`C` (core doc comments, README
      catalog example, PLAN keymap summary, test comment).
- [x] `docs/pitfalls/analysis.md` no longer claims products are pruned;
      `docs/pitfalls/protocol.md` names `sequence.audio_source` and
      `project.changed`.
- [x] Workspace version, README `--version` example and `docs/history.md`
      release notes no longer disagree on the v0.3.0 tag/current schema line.
- [x] Already-landed ticket summaries in `PLAN.md`'s "Next up" paragraph are moved
      into `docs/history.md`, keeping every `T-...` reference intact; PLAN's open
      backlog summaries match `scripts/tickets.sh list`; stale comments in
      `track.rs`, `text.rs`, `docs/rust-notes.md` and the minor expert/README
      doc mismatches are fixed.
- [x] `scripts/doc-budget.sh` (ceilings ratcheted with `--update` where docs
      shrank), `scripts/docs-paths.sh`, `scripts/tickets.sh check`,
      `scripts/version-check.sh` and `RUSTDOCFLAGS="-D warnings" cargo doc --locked
      --no-deps` pass.

## Plan
- Rewrite `main.rs` crate and `say!` docs; fix core key comments and README/PLAN
  key examples.
- Correct the pitfall notes, expert example and README history link; bump
  workspace/product example version to the post-v0.3.0 line and note it in the
  release paragraph.
- Move the landed PLAN "Next up" summaries into a concise `docs/history.md`
  section (trimming old line wraps to stay within the history ceiling) and make
  PLAN's next/open backlog wording accurate and forward-looking.
- Ratchet `scripts/doc-budget.txt` downward for shrunk docs and verify all docs
  guards plus `cargo doc -D warnings`.

## Outcome
Commit range: `3e273e4c..HEAD` (implementation `f30aece3`, rebased onto the
merged nested-sequences schema v38/history v41; intake claim `ab0fc9b2`).
- `crates/nle-cli/src/main.rs`: crate doc now describes the current TUI/CLI/
  protocol/MCP architecture; `say!` names `println!` for the broken-pipe panic.
- Split-key drift fixed in `crates/nle-core/src/edit/clip/split.rs`,
  `crates/nle-core/src/action/mod.rs`, `crates/nle-core/src/edit/tests/effects.rs`,
  `README.md` and `PLAN.md` (`c`/`C` split; `s` is the sequence switcher).
- `docs/pitfalls/analysis.md` no longer claims products are pruned;
  `docs/pitfalls/protocol.md` now names `sequence.audio_source` and
  `project.changed`.
- Workspace version bumped to `0.4.0` (`Cargo.toml`/`Cargo.lock`); README example
  and `docs/history.md` release paragraph record the post-v0.3.0 schema line
  (v38/history v41). `v0.3.0` history stays untouched.
- `PLAN.md` "Next up" landed summaries moved into `docs/history.md` (all `T-...`
  refs kept, nested sequences summary preserved), PLAN keymap/open-backlog
  wording corrected; stale comments fixed in `track.rs`, `text.rs`,
  `docs/rust-notes.md`; `docs/experts.md` example manifest and README history
  link updated.
- Ratcheted `scripts/doc-budget.txt`: PLAN 205→198, history 1087→1083,
  experts/clip 651→650, transitions 7→6.
- Verification: docs budgets/paths/version/tickets/standards, `git diff --check`,
  `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`, focused `nile
  docs_` tests (13 passed) and `behaviour_project::version_names_the_product_and_schema`;
  `CHECK_SKIP_INSTALL=1 scripts/check.sh --quick` reported 5,207 passed, 0
  failed, 0 ignored (shellcheck unavailable locally; CI runs it).
- Review fix: restored the three archive paragraphs after the moved-history
  heading (an initial conflict resolution left only the heading), added
  `docs_grammar::history_archive_keeps_moved_plan_summaries`, trimmed a history
  paragraph to keep the archive within the lowered ceiling (history 1080), and
  restored the PLAN Open / deferred pointer.

Residual risk: semantic prose drift outside guarded docs/keys still needs
review; `0.4.0` is an untagged workspace version until the release tag.
Friction: the concurrent nested-sequences merge advanced the schema pair to
v38/history v41 mid-slice, requiring a rebase and version-word recheck;
line-based doc ceilings meant archiving the long PLAN summary required
reflowing old history paragraphs.
