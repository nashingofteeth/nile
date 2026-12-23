kind: ticket
status: done
area: tooling
branch: fix/audit-coverage
parent:
blocked-by:

# Audit fixes: test coverage gaps and leading-dash flag parity

## Context

Audit pin `d74939b9` S13 findings:

- F13.1: `:cmd` consumes leading-dash tokens as values while clap refuses
  them for path/string flags (`--font`, `--path`), so the front-ends disagree
  and the parity sweep lacks a leading-dash value case.
- F13.2: `PITFALLS.playhead.009` cites nine test files that do not exercise
  `:marker next|prev`; the real guards are the annotation/marker command tests.
- F13.3: `AGENTS.26` cites only the action-parser grammar test; the real
  digit/track/monitor guards are the TUI keys/sync tests.
- F13.4: hostile frame-field coverage misses Text, Gap, group parts and
  timeline/source anchors.
- F13.5: no CLI hostile test for a symlinked project *directory* sharing one
  canonical state directory.
- F13.6: zero-byte media inside a multi-file `import` batch (warn-and-import
  the valid sibling) is unpinned.

## Acceptance

- [x] Leading-dash path/font values are accepted or refused identically by the
      CLI and `:cmd`; parity guard covers `--font -x.ttf` and `--path -x.cube`.
- [x] Playhead marker and active-track registry entries cite the real guards
      (annotation/marker tests; TUI keys/sync tests) and standards pass.
- [x] New hostile coverage pins text/gap/group/anchor malformed frame fields
      refusing cleanly without rewriting, symlinked project directories sharing
      one state dir, and zero-byte media in a multi-file import batch importing
      only the valid sibling.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Allow hyphen values on the text font and effective LUT path clap flags to
  match the existing catalog tokenizer; add the leading-dash parity test.
- Point the two registry rules at their actual guard files.
- Add the hostile tests in a new frame-fields battery and the existing
  hostile ids/io batteries.
- Commit in logical slices, gate, review and close.

## Outcome

Completed on `fix/audit-coverage`, commits `557cb91d`, `5c3271ba`, `d3c7417b`:
- clap `--font` and `--path` accept leading-dash values like the catalog
  parser; parity guard covers `-x.ttf` and `-x.cube`.
- Registry citations point `PITFALLS.playhead.009` at the marker/annotation
  command tests and `AGENTS.26` at the TUI keys/sync guards.
- Hostile tests cover malformed Text/Gap/group/timeline-anchor/source-anchor
  frame fields, a symlinked project directory sharing one canonical state
  directory across split/undo, and zero-byte media in a multi-file import
  batch importing only the valid sibling.
- Gate at `d3c7417b`: 4,577 passed (3,659 default + 918 headless), 0 failed /
  0 ignored; rustdoc, line/complexity/docs budgets, standards, docs-paths and
  release demo passed; local `shellcheck` unavailable. Review clean.

Deferred: none (S13 F13.1–F13.6 resolved).
