kind: ticket
status: proposed
area: mpv-ffmpeg
branch:
parent:
blocked-by:

# Route ffmpeg/ffprobe spawns through a typed command builder in nle-ffmpeg

## Context
Today, `scripts/standards-boundaries.sh` is >1,750 lines of Bash + embedded Python
that parses Rust source with regexes, brace matching, and variable taint tracking
to verify that every `Command::new("ffmpeg" | "ffprobe")` and `run_ffmpeg*` caller
inserts `--` and wraps paths with `local_path_arg` / `local_path_arg_os`.

Regex-based static analysis of Rust is brittle and carries high maintenance cost.
Wrapping `ffmpeg`/`ffprobe` argv assembly in a single typed builder inside
`crates/nle-ffmpeg` lets the Rust type system enforce path escaping and `--`
termination by construction, dramatically shrinking the boundary script.

## Acceptance
- [ ] `crates/nle-ffmpeg` exposes a typed command builder (e.g. `FfmpegCommand` /
      `FfprobeCommand`) whose `input(path)` / `output(path)` methods always apply
      `local_path_arg_os` and emit `--` before the output path, making unguarded
      path arguments unrepresentable through the builder.
- [ ] Production `ffmpeg`/`ffprobe` spawn sites across `crates/nle-ffmpeg` and
      `crates/nle-cli` (waveform, thumbnails, filmstrip, sheet, preview/black,
      trim, detect, probe, sampling, graph export/normalize) migrate to the
      builder.
- [ ] `scripts/standards-boundaries.sh` is simplified so it only forbids raw
      `Command::new("ffmpeg" | "ffprobe")` outside the builder module, with its
      `--self-test` updated accordingly.
- [ ] Unit tests in `crates/nle-ffmpeg` verify dash-prefixed and non-UTF-8 paths
      produce exact argv with `--`, and `scripts/check.sh` passes.

## Plan
- Design a minimal, zero-extra-dependency builder in `crates/nle-ffmpeg` wrapping
  `std::process::Command` (or producing `Vec<OsString>` for pure unit testing)
  with typed methods for flags, `-i` inputs, and the terminal output path.
- Migrate callers in `nle-ffmpeg` first, then `nle-cli`, keeping existing argv
  order byte-identical for deliverable exports.
- Replace the fragile `spawn_guarded` / `run_ffmpeg` taint-tracking block in
  `scripts/standards-boundaries.sh` with a single-module allowlist for raw
  `ffmpeg`/`ffprobe` spawns, updating `docs/standards.toml` pointers if needed.
- Rust concept to highlight: **type-state / builder encapsulation** (making
  security/quoting invariants compile-time properties instead of external regex
  lints).

## Outcome
