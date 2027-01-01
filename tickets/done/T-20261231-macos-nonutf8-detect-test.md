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

Gated `detect_edits_non_utf8_path_lists_but_refuses_rebuild` off macOS with
rationale; focused `behaviour_detect` passes (Linux).
