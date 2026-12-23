kind: ticket
status: done
area: atem
branch: fix/audit-manifest-utf8
parent:
blocked-by:

# Audit fixes: exact ATEM manifest frames and non-UTF-8 export inputs

## Context

Audit pin `d74939b9` remaining findings:

- S01 F05.1: `atem.rs` manifest durations were parsed as f64 and multiplied by
  `secs_f64(&fps)` then rounded, so `"2.05"` at 30 fps (exactly 61.5 frames)
  rounded down to 61 instead of half-away-from-zero 62.
- S08 F08.2: graph `input_args` rendered asset paths through lossy
  `local_path_arg`, so a non-UTF-8 asset path compiled and spawned ffmpeg with
  U+FFFD bytes instead of a typed refusal like `NonUtf8Output`/`TrimError::NonUtf8`.

## Acceptance

- [x] Manifest program/part/program-graphic durations parse exact rational
      seconds and round half away from zero to whole frames; overflow still
      reaches the checked-tail refusal.
- [x] Non-UTF-8 input paths refuse with a typed `ExportError::NonUtf8Input`
      before script creation or ffmpeg spawn across export/audio/still paths.
- [x] Focused tests and full `scripts/check.sh` pass; review clean.

## Plan

- Add one manifest duration→frames helper using `parse_time`/`whole_frames`
  with approximate fallback only for exponent notation and saturation for
  overflowing values; guard 2.05 at 30 and huge duration.
- Add `NonUtf8Input` and validate every `ExportPlan.inputs` path at export,
  audio-master and still entry points; guard unix raw-byte project.
- Commit, gate, review and close.

## Outcome

Completed on `fix/audit-manifest-utf8`, commits `81a87fa9`, `9e89a965`, `22126f9b`, `35b858c6`:
- ATEM manifest durations parse exact rational seconds and round half away
  from zero via `whole_frames`; `1e19`/`1e400`/`inf` saturate to `i64::MAX`
  so open tails still refuse, while NaN/negative values map to zero frames so
  the cut is skipped instead of falling back to media length.
- Export/audio-master/still paths reject non-UTF-8 input paths with
  `ExportError::NonUtf8Input` before script creation or spawn; normalize
  measurement now refuses non-UTF-8 inputs before its own temp script/spawn.
- Gate at `35b858c6`: 4,615 passed (3,684 default + 931 headless), 0 failed /
  0 ignored; rustdoc, budgets, standards, docs paths and release demo passed;
  local `shellcheck` unavailable. Review clean after F01.1/F02.1 fixes.

Deferred: none (S01 F05.1 and S08 F08.2 resolved).
