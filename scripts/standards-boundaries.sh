#!/usr/bin/env bash
# Static boundary and invocation guards (Standards Slice 1).
#
# Usage: scripts/standards-boundaries.sh [--self-test]
#
# Checks crate purity (no process/network/ffmpeg in nle-core or nle-protocol),
# expert/client boundaries, frozen runtime dependencies, no-shell ffmpeg/mpv
# invocation with -- terminators and isolated mpv config/IPC, and self-tests
# seeded violations in a throwaway tree.
set -euo pipefail
set -f

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${BOUNDARY_ROOT:-$self_dir/..}" && pwd -P)

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp" "$tmp.keep"' EXIT
  mkdir -p "$tmp/scripts" "$tmp/crates/nle-core/src" "$tmp/crates/nle-protocol/src" \
    "$tmp/crates/nle-expert-kit/src" "$tmp/crates/nle-ffmpeg/src/graph" \
    "$tmp/crates/nle-ffmpeg/src/sampling" "$tmp/crates/nle-cli/src" \
    "$tmp/experts/clip/src"
  cp "$0" "$tmp/scripts/standards-boundaries.sh"
  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = "1"
EOF
  for crate in nle-core nle-protocol nle-expert-kit nle-ffmpeg nle-cli; do
    printf '[package]\nname = "%s"\n\n[dependencies]\nserde.workspace = true\n' "$crate" \
      > "$tmp/crates/$crate/Cargo.toml"
    printf 'pub fn ok() {}\n' > "$tmp/crates/$crate/src/lib.rs"
  done
  cat > "$tmp/crates/nle-ffmpeg/Cargo.toml" <<'EOF'
[package]
name = "nle-ffmpeg"

[dependencies]
serde.workspace = true
EOF
  for f in trim.rs detect.rs probe.rs sampling/ffmpeg.rs graph/export.rs; do
    cat > "$tmp/crates/nle-ffmpeg/src/$f" <<'EOF'
fn args() {
    let _ = local_path_arg(output);
    let _ = "--";
}
EOF
  done
  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn() {
    let _ = "--no-config";
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
EOF
  cat > "$tmp/experts/clip/Cargo.toml" <<'EOF'
[package]
name = "clip"

[dependencies]
nle-core = { path = "../../crates/nle-core" }
EOF
  printf 'pub fn expert_ok() {}\n' > "$tmp/experts/clip/src/lib.rs"

  run() { BOUNDARY_ROOT="$tmp" "$self"; }
  run >/dev/null || {
    echo "standards-boundaries: self-test: valid fixture failed" >&2
    exit 1
  }
  expect_fail() {
    if run >/dev/null 2>&1; then
      echo "standards-boundaries: self-test missed: $1" >&2
      exit 1
    fi
  }
  cp -R "$tmp" "$tmp.keep"
  restore() { rm -rf "$tmp"; cp -R "$tmp.keep" "$tmp"; }

  printf 'fn bad() { let _ = Command::new("ffmpeg"); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core process spawn"
  restore

  printf 'use std::fs;\n' > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol file I/O"
  restore

  printf 'fn bad() { let _ = Command::new("ffmpeg"); }\n' \
    > "$tmp/crates/nle-expert-kit/src/bad.rs"
  expect_fail "expert-kit ffmpeg spawn"
  restore

  printf 'fn bad() { std::fs::write("nile.json", b"x"); }\n' \
    > "$tmp/crates/nle-expert-kit/src/bad.rs"
  expect_fail "expert-kit nile.json write"
  restore

  printf 'fn bad() { let _ = Command::new("ffmpeg"); }\n' \
    > "$tmp/experts/clip/src/bad.rs"
  expect_fail "expert ffmpeg spawn"
  restore

  printf 'fn bad() { std::fs::write(".nile/x", b"x"); }\n' \
    > "$tmp/experts/clip/src/bad.rs"
  expect_fail "expert .nile write"
  restore

  printf 'fn bad() { let _ = std::fs::read_to_string("expert.json"); }\n' \
    > "$tmp/crates/nle-cli/src/bad.rs"
  expect_fail "nile reads expert.json"
  restore

  printf '[package]\nname = "nle-core"\n\n[dependencies]\nserde.workspace = true\nnewdep = "1"\n' \
    > "$tmp/crates/nle-core/Cargo.toml"
  expect_fail "runtime dependency allowlist"
  restore

  cat > "$tmp/crates/nle-ffmpeg/src/trim.rs" <<'EOF'
fn args() {
    let _ = local_path_arg(output);
}
EOF
  expect_fail "missing -- terminator"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn() {
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
EOF
  expect_fail "missing mpv --no-config"
  restore

  echo "standards-boundaries: self-test ok"
  exit 0
fi

if [ "${1:-}" != "" ]; then
  echo "usage: scripts/standards-boundaries.sh [--self-test]" >&2
  exit 2
fi

if ! command -v python3 >/dev/null 2>&1; then
  echo "standards-boundaries: python3 is required for the source guards" >&2
  exit 1
fi
BOUNDARY_ROOT="$root" python3 - <<'PY'
from __future__ import annotations

import os
import re
import sys
import tomllib
from pathlib import Path

root = Path(os.environ["BOUNDARY_ROOT"])
errors: list[str] = []


def add(path: str, line: int, why: str) -> None:
    errors.append(f"{path}:{line}: {why}")


def strip_comments(text: str) -> str:
    """Remove Rust comments while preserving string literals and newlines."""
    out: list[str] = []
    i = 0
    n = len(text)
    while i < n:
        c = text[i]
        if c == "/" and i + 1 < n and text[i + 1] == "/":
            while i < n and text[i] != "\n":
                out.append(" ")
                i += 1
        elif c == "/" and i + 1 < n and text[i + 1] == "*":
            out.append("  ")
            i += 2
            while i < n:
                if text.startswith("*/", i):
                    out.append("  ")
                    i += 2
                    break
                out.append("\n" if text[i] == "\n" else " ")
                i += 1
        elif c == "r" and i + 1 < n and text[i + 1] in '#"':
            j = i + 1
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                end = text.find('"' + "#" * hashes, j + 1)
                endpos = n if end == -1 else end + 1 + hashes
                out.append(text[i:endpos])
                i = endpos
            else:
                out.append(c)
                i += 1
        elif c in {'"', "'"}:
            # Copy ordinary strings/chars verbatim (quote can be a lifetime).
            if c == "'" and not (
                i + 2 < n
                and (
                    (text[i + 1] != "\\" and text[i + 2] == "'")
                    or (
                        text[i + 1] == "\\"
                        and i + 3 < n
                        and text[i + 3] == "'"
                    )
                )
            ):
                out.append(c)
                i += 1
                continue
            out.append(c)
            i += 1
            while i < n:
                ch = text[i]
                out.append(ch)
                i += 1
                if ch == "\\" and i < n:
                    out.append(text[i])
                    i += 1
                elif ch == c:
                    break
        else:
            out.append(c)
            i += 1
    return "".join(out)


def scan_file(path: Path, patterns: list[tuple[str, str]]) -> None:
    if not path.is_file():
        return
    text = strip_comments(path.read_text())
    rel = path.relative_to(root).as_posix()
    for pattern, why in patterns:
        for m in re.finditer(pattern, text):
            line = text.count("\n", 0, m.start()) + 1
            add(rel, line, why)
            break


def files_under(*dirs: str) -> list[Path]:
    out: list[Path] = []
    for d in dirs:
        base = root / d
        if base.is_dir():
            out.extend(sorted(base.rglob("*.rs")))
    return out


def read_lines(path: Path) -> list[str]:
    text = strip_comments(path.read_text())
    return text.splitlines()


# 1. Crate purity and client/expert boundaries.
for crate in ("nle-core", "nle-protocol", "nle-expert-kit", "nle-ffmpeg", "nile-cli"):
    dir_name = "nle-cli" if crate == "nile-cli" else crate
    base = root / "crates" / dir_name / "src"
    for path in sorted(base.rglob("*.rs")) if base.is_dir() else []:
        if crate == "nle-core":
            scan_file(
                path,
                [
                    (r"\bCommand::new\b", "nle-core must not spawn processes"),
                    (r"\bstd::process::Command\b", "nle-core must not import process command"),
                    (r"\bstd::net::", "nle-core must not use network"),
                    (r"\b(?:TcpStream|TcpListener|UdpSocket|UnixStream|UnixListener)\b",
                     "nle-core must not use sockets"),
                    (r"\bnle_ffmpeg\b", "nle-core must not import nle-ffmpeg"),
                ],
            )
        elif crate == "nle-protocol":
            scan_file(
                path,
                [
                    (r"\bstd::fs\b", "nle-protocol must not do filesystem I/O"),
                    (r"\bstd::process\b", "nle-protocol must not use processes"),
                    (r"\bstd::net\b", "nle-protocol must not use the network"),
                    (r"\bCommand::new\b", "nle-protocol must not spawn processes"),
                    (r"\b(?:OpenOptions|File::)\b", "nle-protocol must not open files"),
                    (r"\b(?:TcpStream|TcpListener|UdpSocket|UnixStream|UnixListener)\b",
                     "nle-protocol must not use sockets"),
                ],
            )
        elif crate == "nle-expert-kit":
            scan_file(
                path,
                [
                    (r'Command::new\s*\(\s*"(?:ffmpeg|ffprobe|mpv)"',
                     "expert-kit must not spawn ffmpeg/mpv"),
                    (r'"(?:[^"]*)(?:nile\.json|\.nile)[^"]*"',
                     "expert-kit must not handle nile.json/.nile paths"),
                ],
            )
        else:
            scan_file(
                path,
                [
                    (r'"expert\.json"', "nile must not read expert.json"),
                    (r'Command::new\s*\(\s*"(?:clipgen|course)"',
                     "nile must not run expert binaries"),
                ],
            )
    for cargo in sorted((root / "crates").glob("*/Cargo.toml")) if (root / "crates").is_dir() else []:
        try:
            data = tomllib.loads(cargo.read_text())
        except tomllib.TOMLDecodeError as exc:
            add(cargo.relative_to(root).as_posix(), 1, f"invalid TOML: {exc}")
            continue
        deps = data.get("dependencies", {})
        if isinstance(deps, dict):
            for key in deps:
                if key in {"nle-expert-kit", "clip", "course"} and cargo.parent.name in {
                    "nle-core", "nle-ffmpeg", "nle-protocol", "nle-cli"
                }:
                    add(cargo.relative_to(root).as_posix(), 1,
                        f"nile crate must not depend on experts: {key}")

# 2. Expert sources: no ffmpeg spawn or direct nile-owned writes.
expert_files = files_under(*(
    str(p.relative_to(root)) for p in sorted((root / "experts").glob("*/src"))
)) if (root / "experts").is_dir() else []
for path in expert_files:
    scan_file(
        path,
        [
            (r'Command::new\s*\(\s*"(?:ffmpeg|ffprobe|mpv)"',
             "experts must not spawn ffmpeg/mpv"),
            (r'"(?:[^"]*)(?:ffmpeg|ffprobe)[^"]*"',
             "experts must not name ffmpeg/ffprobe commands"),
        ],
    )
    rel = path.relative_to(root).as_posix()
    for lineno, line in enumerate(read_lines(path), 1):
        if not re.search(r"\b(?:fs|File|OpenOptions)::?(?:write|create|create_dir|create_dir_all|remove_file|remove_dir_all|rename|copy|read|read_to_string)?", line):
            continue
        if re.search(r"nile\.json|(?:^|[^A-Za-z0-9_])\.nile\b", line):
            if re.search(r"\b(?:fs::(?:write|create|create_dir|create_dir_all|remove_file|remove_dir_all|rename|copy|read|read_to_string)|OpenOptions|File::create)\b", line):
                add(rel, lineno, "experts must not read/write nile.json or .nile directly")

# 3. Frozen runtime dependency allowlist.
ALLOWED_WORKSPACE = {
    "clap", "anyhow", "thiserror", "serde", "serde_json", "num-rational", "tempfile",
}
ALLOWED_EXTERNAL = ALLOWED_WORKSPACE | {"ratatui", "crossterm"}
ALLOWED_INTERNAL = {"nle-core", "nle-ffmpeg", "nle-protocol", "nle-expert-kit"}
workspace = root / "Cargo.toml"
if workspace.is_file():
    try:
        data = tomllib.loads(workspace.read_text())
    except tomllib.TOMLDecodeError as exc:
        add("Cargo.toml", 1, f"invalid TOML: {exc}")
    else:
        for key in data.get("workspace", {}).get("dependencies", {}):
            if key not in ALLOWED_WORKSPACE:
                add("Cargo.toml", 1,
                    f"workspace dependency {key!r} is not on the frozen allowlist")
    for cargo in sorted(root.glob("**/Cargo.toml")):
        if any(part in {"target", ".git", ".worktrees", ".review"} for part in cargo.parts):
            continue
        if cargo == workspace:
            continue
        rel = cargo.relative_to(root).as_posix()
        try:
            data = tomllib.loads(cargo.read_text())
        except tomllib.TOMLDecodeError as exc:
            add(rel, 1, f"invalid TOML: {exc}")
            continue
        deps = data.get("dependencies", {})
        if not isinstance(deps, dict):
            continue
        for key in deps:
            if key in ALLOWED_INTERNAL or key in ALLOWED_EXTERNAL:
                continue
            add(rel, 1, f"runtime dependency {key!r} is not on the frozen allowlist")

# 4. ffmpeg/mpv invocation hygiene.
for path in files_under("crates/nle-ffmpeg/src", "crates/nle-cli/src"):
    scan_file(
        path,
        [
            (r'Command::new\s*\(\s*"(?:sh|bash|/bin/sh|/bin/bash)"',
             "spawn through a shell is forbidden"),
            (r'"(?:sh|bash)\s+-c\b', "shell -c invocation is forbidden"),
        ],
    )

FFMPEG_ARGV = [
    "crates/nle-ffmpeg/src/trim.rs",
    "crates/nle-ffmpeg/src/detect.rs",
    "crates/nle-ffmpeg/src/probe.rs",
    "crates/nle-ffmpeg/src/sampling/ffmpeg.rs",
    "crates/nle-ffmpeg/src/graph/export.rs",
]
for rel in FFMPEG_ARGV:
    path = root / rel
    if not path.is_file():
        add(rel, 1, "expected ffmpeg argv builder is missing")
        continue
    text = strip_comments(path.read_text())
    if '"--"' not in text:
        add(rel, 1, "ffmpeg argv builder must place positional paths after --")
    if "local_path_arg" not in text:
        add(rel, 1, "ffmpeg argv builder must route paths through local_path_arg")

mpv = root / "crates/nle-cli/src/mpv.rs"
if not mpv.is_file():
    add("crates/nle-cli/src/mpv.rs", 1, "mpv wrapper is missing")
else:
    text = strip_comments(mpv.read_text())
    if '"--no-config"' not in text:
        add("crates/nle-cli/src/mpv.rs", 1, "mpv must be spawned with --no-config")
    if '"--input-ipc-server=' not in text:
        add("crates/nle-cli/src/mpv.rs", 1, "mpv must use an isolated --input-ipc-server socket")
    if 'Command::new("mpv")' not in text:
        add("crates/nle-cli/src/mpv.rs", 1, "mpv wrapper must keep the Command::new(\"mpv\") spawn")

if errors:
    for err in errors:
        print(f"standards-boundaries: {err}", file=sys.stderr)
    print(f"standards-boundaries: {len(errors)} violation(s)", file=sys.stderr)
    sys.exit(1)
print("standards-boundaries: ok (crate purity, expert boundaries, dependency allowlist, argv/mpv guards)")
PY
