kind: ticket
status: done
area: tooling
branch: fix/macos-nonutf8-detect

# Gate the non-UTF-8 detect path test off macOS

## Context
CI run 53087892520 `check` job: Linux check passed, macOS failed in
`behaviour_detect::detect_edits_non_utf8_path_lists_but_refuses_rebuild` at
`std::fs::rename(...).unwrap()` with `Os { code: 92, message: "Illegal byte
sequence" }`: APFS rejects invalid-UTF-8 filenames.

## Acceptance
- [x] The test is gated off macOS with rationale; Linux coverage remains.
- [x] Focused `behaviour_detect` passes; fmt/diff/tickets pass.

## Plan
Tighten the test cfg to `all(unix, not(target_os = "macos"))` and note why.

## Outcome

Branch `fix/macos-nonutf8-detect`, commit range `356e60ce..HEAD`. Gated
`detect_edits_non_utf8_path_lists_but_refuses_rebuild` with
`cfg(all(unix, not(target_os = "macos")))` and rationale. Focused
`behaviour_detect` 5 passed, 0 failed, 0 ignored (Linux); fmt, tickets and diff
checks pass. Residual risk: macOS no longer exercises non-UTF-8 detect-path
coverage because APFS cannot create the fixture name; Linux/other Unix keeps
it.
- Quick gate (`scripts/check.sh --quick`): 5,178 passed, 0 failed, 0 ignored.
