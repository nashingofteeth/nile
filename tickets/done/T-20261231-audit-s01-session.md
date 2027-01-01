kind: ticket
status: done
area: tooling
branch: fix/audit-s01-session
parent:
blocked-by:

# Fix S01 session boundary, track transitions, slicing and transition query

## Context
The 2026-12-31 S01 audit found five session/model coupling and safety issues:
- F01.1: `session_boundary.rs` checks a fixed forbidden-string list and misses
  direct `nle_core::action::run_action` or raw edit ops; `cmd/project/add.rs`
  calls `nle_core::action::run_action` directly for its preflight clone, and
  the guard has no self-test proving a mutated fixture is caught.
- F01.2: `tui/keys/extend/plan.rs` used raw `checked_div(source, speed)` —
  already fixed on main `51b602b7` by S06 (`T-20261231-audit-s06-speed`): the
  plan uses `checked_offset_of_source` and
  `extend_plan_crosses_the_source_boundary_through_the_checked_helper`.
- F01.3: `edit::add_transition`/`edit::transition_at` take an explicit track
  with plain names, unlike AGENTS.15's plain-wraps-first-video-track rule;
  `edit/tests/tracks.rs` only guards trim/split/delete.
- F01.4: `Timeline::slice_range` uses panicking `source_time`/`Segment::duration`
  and unchecked `+`/`-` arithmetic despite its `Result` API; chunked export in
  `cmd/schedule/run.rs` calls it on potentially hostile validated rationals.
- F01.5: `tui/keys/fx/transition.rs` calls `edit::transition_at` directly from
  the TUI frontend rather than through the session/model query surface.

## Acceptance
- [x] F01.1: `session_boundary.rs` scans all production nle-cli source
      (including session with explicit allowed-frontend rationale) for direct
      `action::run_action`, raw `Document`/`EditOp` apply, `.edit`/`.edit_actions`,
      and non-allowlisted `edit::` items; `add.rs` preflight routes through a
      session helper; mutated-fixture tests prove direct `run_action`,
      `Document::apply` and an edit op are caught.
- [x] F01.2: Verified fixed by main `51b602b7`/S06 (`plan.rs` uses
      `checked_offset_of_source`, guard test exists); no duplicate change.
- [x] F01.3: `add_transition_on`/`transition_at_on` take the explicit track and
      plain `add_transition`/`transition_at` wrap the first video track; all
      callers updated; `edit/tests/tracks.rs` guards transition track targeting
      and stale tracks; `AGENTS.15` registry points at the guard; `AGENTS.md`
      untouched.
- [x] F01.4: `slice_range` does all boundary/duration/source arithmetic with
      checked helpers and returns `TimelineError::Corrupt` instead of panicking;
      `slice_range_refuses_hostile_rationals_instead_of_panicking` (and a
      schedule caller guard) pin it; normal slicing/chunk behavior unchanged.
- [x] F01.5: TUI transition target query goes through the session layer
      (`Session::transition_at`), no production direct `edit::` query in TUI;
      boundary guard forbids non-allowlisted `edit::` access; call sites and
      tests updated.
- [x] Focused and full core/CLI suites, clippy, rustdoc, fmt, line/complexity/
      doc budgets, standards, boundaries, tickets, docs-paths and diff pass;
      quick gate left to the primary session after merge.

## Plan
- Add session preflight/query helpers; route `add`/`:add` and the TUI
  transition menu through them; move the test-only trim shim into TUI tests.
- Refactor the boundary guard into a reusable scanner with comment stripping,
  explicit allowlists and mutated-fixture tests.
- Rename transition APIs to `_on`, add plain first-video wrappers, update all
  workspace callers and add the track-targeting/stale-track guard test.
- Convert `slice_range` arithmetic to checked helpers and add hostile-rational
  tests in core and schedule.
- Run focused tests, full core/CLI suites and all non-quick-gate checks, then
  close the ticket to `tickets/done/`.

## Outcome
- Branch `fix/audit-s01-session`, base `51b602b7`; commits `a852d378` (claim),
  `87ef1c52` (F01.3), `78333f31` (F01.4), `36923fb2` (F01.1/F01.5), plus this
  ticket-close commit.
- F01.1/F01.5: `session/edit.rs` now owns `action_would_apply` (shared by
  `nile add` and TUI `:add`), `project_after_batch` (extend preview) and
  `Session::transition_at` (TUI transition menu); `cmd/project/add.rs`,
  `tui/keys/command/io.rs`, `tui/keys/extend/plan.rs` and
  `tui/keys/fx/transition.rs` no longer call `nle_core::action::run_action`,
  raw `EditOp::apply` or `edit::transition_at`. `session_boundary.rs` now scans
  every production `.rs` file (including `session/` with explicit allowed
  frontends) after stripping comments/strings, forbids direct
  `action::run_action`, `Document::apply`/raw `.apply(`, `EditOp::`, raw
  Document edit/save/construction and non-allowlisted `edit::` items, and
  tests mutated fixtures for run_action, Document::apply, an edit op/query and
  brace import. Test-only `trim_key` moved into `tui/tests/playhead.rs`.
- F01.2: confirmed `crates/nle-cli/src/tui/keys/extend/plan.rs` uses
  `checked_offset_of_source` and
  `tui::tests::extend::extend_plan_crosses_the_source_boundary_through_the_checked_helper`
  exists at `51b602b7`; no duplicate change made.
- F01.3: `edit::add_transition_on`/`transition_at_on` take explicit tracks;
  plain `add_transition`/`transition_at` wrap `video_track_index`. All
  workspace callers (core, store, ffmpeg, TUI tests) updated;
  `edit::tests::tracks::transition_ops_take_explicit_tracks_and_plain_names_wrap_the_first_video_track`
  covers audio-at-0/video-at-1 targeting, stale-track refusal and plain
  queries; added to `docs/standards.toml` `AGENTS.15`. `AGENTS.md` untouched.
- F01.4: `Timeline::slice_range` uses `checked_sub`/`checked_add`/
  `checked_duration`/`checked_source_time` and maps overflow to
  `TimelineError::Corrupt`; `timeline::tests::model::slice_range_refuses_hostile_rationals_instead_of_panicking`
  covers both source-time and slice-length overflow, and
  `cmd::schedule::tests::chunk_project_turns_a_hostile_slice_into_an_error_not_a_panic`
  pins the chunk caller.
- Verification observed: focused `nle-core` tracks 12 passed,
  timeline model 14, schedule tests 20, `tests::session_boundary` 2,
  add filter 31, `transition_form` 19; full `cargo test --locked -p nle-core`
  1,153 passed, 0 failed, 0 ignored; full `cargo test --locked -p nile`
  1,654 passed, 0 failed, 0 ignored; extra `nle-store`/`nle-ffmpeg` 328 passed;
  clippy default and headless `--no-default-features` all-targets `-D warnings`,
  rustdoc `RUSTDOCFLAGS="-D warnings" cargo doc --locked --no-deps`,
  `cargo fmt --all --check`, line-budget, complexity-budget (20 entries),
  doc-budget (31 docs, 4,684 lines), standards (434 rules), standards-boundaries
  self-test/live, docs-paths self-test/live, version-check self-test/live,
  tickets self-test/check (9 open, 1 active, 159 done, 2 dropped before this
  close), `git diff --check`, and Python scripts/tests 99 / python/ml 17 pass.
- Review follow-up: `session_boundary.rs` now squashes whitespace around
  punctuation before matching, catches wildcard/brace/module imports and
  `action::run_action` brace imports, scopes `.apply` receivers per file
  (`self` only in serve, `document`/`op`/`client` only in session), and scans
  allowlisted files for forbidden needles/non-allowlisted `edit::` items
  instead of skipping them; mutated fixtures pin wildcard/brace/module/spaced
  and allowlisted-file bypasses; subsequent pass runs import/action scans on the
  squashed source, catches spaced `::` imports, brace-group `edit`/`action`
  aliases and aliased `Document`/`EditOp`; the import/action scan is now
  token-based on a `source_tokens` stream (whitespace/newline/`::`-spacing and
  brace-group `self as` aliases included), with fixtures for each and a
  negative fixture for allowed `EditError as E`; further pass handles braced
  wildcard imports, module function-item references/parenthesized calls, and
  `extern crate nle_core as` alias chains; also flags `nle_core` root glob
  imports and root re-exports of edit ops/`run_action` (`delete_under`, `split`,
  `trim_*`, `paste`, `clamp_*`, etc.) with fixtures.
- Quick gate (`scripts/check.sh --quick`): 5,171 passed, 0 failed, 0 ignored
  (pre-review and post-review-fix rerun).
