kind: ticket
status: done
area: docs
branch: fix/audit-tui
parent:
blocked-by:

# Audit fixes: TUI messages, hints, width, dump keys and title wiring

## Context

Audit pin `d74939b9` S11 and S01 findings:

- F11.1: `note_terminal_width` subtracts a 4-column gutter while `render_timeline` uses `TRACK_GUTTER_W = 5`, so `timeline_width` and rendered `bar_w` differ by one column on multi-track terminals.
- F11.2: `--dump-keys` help/docs advertise `\n` = Enter and `\e` = Esc, but `dump_with_dir` only decodes literal newline/tab/ESC bytes.
- F11.3: `FakeMpv` has `Call::SetTitle` but no test asserts it; media-title routing lives inline in the event loop.
- F11.4: AGENTS.48 says render tests print grids before assertions, but tests put the captured grid in assertion failure messages instead (user approved correcting the AGENTS/registry wording).
- F11.5: the empty markers panel hand-writes "a adds one at the playhead" outside `hints_for`; the single-source test allowlists it.
- F01.1: `run_command` calls `app.fail(&msg)` and returns `Some(msg)`, so `command_key` writes the message twice.
- F02.1: `select_sequence` sets a message and returns it; `:sequence use`/`:sequence N` then write it twice.
- F03.1: AGENTS.39/40 `enforced_by` still cite `tui/tests/sync.rs`, which does not test the claimed `hints_for`/`COMMAND_HELP`/notice-count guards.

## Acceptance

- [x] Multi-track `timeline_width` uses the same gutter as rendered `bar_w`; a guard ties them to one constant.
- [x] `--dump-keys` decodes `\n`/`\e` (and keeps raw control bytes) with a dump guard.
- [x] Media-title decision is a pure helper tested through `FakeMpv::Call::SetTitle` (clip changes, gap, caching).
- [x] AGENTS.md and `docs/standards.toml` AGENTS.48 wording matches how render tests capture grids.
- [x] Empty markers panel no longer hand-writes a key legend and the hints allowlist drops it.
- [x] Refused `:cmd` errors and `:sequence` switches write one notice; tests cover both paths.
- [x] AGENTS.39/40 registry guard citations name the actual tests; `scripts/standards.sh` passes.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Use the timeline gutter constant in `note_terminal_width`; add multi-track width guard.
- Decode documented escapes in dump key feeding; add render dump test.
- Extract `sync_media_title` in `run.rs`; add preview test asserting `Call::SetTitle` calls.
- Update AGENTS.48 and its registry rule; remove marker panel hint and allowlist entry with a render assertion.
- Return `None` after `app.fail` in `run_command`; make `select_sequence` return success bool and leave its notice to one `set_message`; add notice-count guards.
- Replace stale AGENTS.39/40 guard citations; commit in logical slices, gate, review and close.

## Outcome

Completed on `fix/audit-tui`, commits `137204e7..9608a085`:
- `TRACK_GUTTER_W` is shared by timeline math and rendering, with a rendered
  cut-column guard;
- `--dump-keys` decodes only documented `\n`/`\e` (raw controls still work,
  literal `\t` stays literal) with raw/literal dump guards;
- `run::sync_media_title` is a tested helper (`Call::SetTitle` across clips
  with two assets, gap and cache);
- AGENTS.48 wording and registry match assertion-failure grid capture
  (approved AGENTS edit);
- empty markers panel has no hand-written key legend;
- refused `:cmd` errors and `:sequence` switches write one notice (`run_command`
  returns None after `fail`; `select_sequence` returns bool);
- AGENTS.39/40 cite the real keys/hints/markers/help/ripple/visual guards.

Full gate at `9608a085`: 4551 passed (3639 default + 912 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Final review clean
after two rounds of guard/citation tightening.

Deferred: `scripts/standards.sh` verifies cited paths exist, not that every
clause of a compound rule is exercised; a later tooling pass could check
clause coverage.
