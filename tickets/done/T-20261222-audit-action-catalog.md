kind: ticket
status: done
area: protocol
branch: fix/audit-action-catalog
parent:
blocked-by:

# Audit fixes: action catalog parsing and guard integrity

## Context

Audit pin `d74939b9` S07 findings:

- F07.1: `replace-range` bypasses `parse_at`/`ParseDefaults.at`, so `:replace-range` without `--at` refuses instead of defaulting to the TUI playhead.
- F07.2: `COMMAND_HELP` omits `:replace-range` although `parse_verb` accepts it; the parity snapshot pins the omission.
- F07.3: `effect_from_args` ignores flags owned by other effect kinds instead of refusing them.
- F07.4: `--index` is silently dropped when `--at` is present on an effect add/key.
- F07.5: the reverse parser-footprint guard omits `parse/text.rs` and `parse/replace.rs`.
- F07.6: `AGENTS.36`'s `enforced_by` cites `action/tests/run/replace.rs` instead of the actual range guards (`run/clip.rs`, `parse_lift.rs`).
- F07.7: the parse defaults table omits `split-all`, `text add/set`, `annotation add --expect`, and `replace-range`.

## Acceptance

- [x] `:replace-range` without `--at` uses the playhead default; the shared defaults table covers all omitted verbs.
- [x] `:help` lists `:replace-range` and the parity snapshot matches.
- [x] Effect kinds refuse flags they do not own (both CLI and `:cmd`); `--index` with `--at` refuses naming `--index`.
- [x] The parser-footprint guard scans `parse/text.rs` and `parse/replace.rs`.
- [x] `AGENTS.36` cites the actual range guard tests and `scripts/standards.sh` passes.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Use `parse_at(f, d)` in `parse/replace.rs` and update usage text/doc.
- Add `:replace-range` to `COMMAND_HELP` and `scripts/parity/cmd-help.txt`; add a help test that checks every parse verb is listed.
- Add an `EffectArgs` field-ownership table mirroring `expect_from_args`; reject foreign flags by name, and reject `--index` with `--at`.
- Add the two missing parser modules to the footprint `PARSER` array and extend grammar refusal/stray-flag tests.
- Add the omitted defaultable verbs to `parse_defaults.rs`; correct AGENTS.36's `enforced_by` paths.

## Outcome

Completed on `fix/audit-action-catalog`, commits `17be8817..015a1163`:
- `replace-range` now takes `--at` through `parse_at`/`ParseDefaults` (playhead
  default); `parse_defaults.rs` covers `split-all`, `text add/set`,
  `adjustment add`, `annotation add --expect`, and `replace-range`;
- `COMMAND_HELP` and `scripts/parity/cmd-help.txt` list `:replace-range`, with
  a parse-verb coverage test;
- `effect_from_args` enforces per-kind flag ownership and refuses `--at` +
  `--index` by name;
- the reverse parser-footprint guard scans every `action/parse` module
  (`text`, `replace`, `adjustment` added);
- `AGENTS.36` cites `action/tests/run/clip.rs` and `parse_lift.rs`.

Full gate at `015a1163`: 4527 passed (3622 default + 905 headless), 0 failed /
0 ignored; local `shellcheck` unavailable (CI runs it). Review clean after
F01.1 (adjustment defaults row) and F02.1 (adjustment parser module) fixes.

Deferred: the parse-verb help test uses a hardcoded verb list; a single
parse-verb registry would keep that guard automatic. `scripts/standards.sh`
still validates only `enforced_by` path existence (entries carry no test-name
field).
