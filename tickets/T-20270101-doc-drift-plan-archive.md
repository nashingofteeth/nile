kind: ticket
status: active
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
- Workspace/README version words still say `0.3.0` alongside project v37/history
  v40/render 17, while the immutable `v0.3.0` tag shipped project v32/history
  v35/render 15; SemVer policy calls for a minor bump on schema breaks.
- `PLAN.md` line 10 ("Next up") is a ~4,000-character landed changelog, and the
  open-backlog summaries still list only nested/GPU/GUI/two merge tickets
  despite many 2026-12-31/2027-01-01 open proposals.
- Stale comments remain in `crates/nle-core/src/timeline/track.rs` (single-video
  track assumption), `crates/nle-ffmpeg/src/graph/text.rs` (nonexistent `preview`
  parameter) and `docs/rust-notes.md` (`mod cmd` placement vs path imports).
- Minor: `docs/experts.md`'s example manifest omits `certifications`/the certify
  acceptance entry; README points milestone history only at `PLAN.md`.

## Acceptance
- [ ] `crates/nle-cli/src/main.rs` crate-level doc reflects the current architecture
      without stale milestone status, and the `say!` doc comment accurately names
      `println!` where it explains broken-pipe panics.
- [ ] Every stale split-key reference names `c`/`C` (core doc comments, README
      catalog example, PLAN keymap summary, test comment).
- [ ] `docs/pitfalls/analysis.md` no longer claims products are pruned;
      `docs/pitfalls/protocol.md` names `sequence.audio_source` and
      `project.changed`.
- [ ] Workspace version, README `--version` example and `docs/history.md`
      release notes no longer disagree on the v0.3.0 tag/current schema line.
- [ ] Already-landed ticket summaries in `PLAN.md`'s "Next up" paragraph are moved
      into `docs/history.md`, keeping every `T-...` reference intact; PLAN's open
      backlog summaries match `scripts/tickets.sh list`; stale comments in
      `track.rs`, `text.rs`, `docs/rust-notes.md` and the minor expert/README
      doc mismatches are fixed.
- [ ] `scripts/doc-budget.sh` (ceilings ratcheted with `--update` where docs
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
