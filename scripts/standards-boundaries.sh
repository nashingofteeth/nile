#!/usr/bin/env bash
# Static boundary and invocation guards (Standards Slice 1).
#
# Usage: scripts/standards-boundaries.sh [--self-test]
#
# Checks crate purity (no filesystem/process/network/ffmpeg in nle-core or nle-protocol),
# expert/client boundaries, frozen runtime dependencies, no-shell ffmpeg/mpv
# invocation with -- terminators and isolated mpv config/IPC, loopback-only
# networking, cargo ownership, quiet monitor renders, Rex pane lifecycle/order
# and protocol timeout ownership, with seeded self-tests in a throwaway tree.
set -euo pipefail
set -f

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${BOUNDARY_ROOT:-$self_dir/..}" && pwd -P)

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp" "$tmp.keep" "$tmp.review"' EXIT
  mkdir -p "$tmp/scripts" "$tmp/crates/nle-core/src" "$tmp/crates/nle-store/src" "$tmp/crates/nle-protocol/src" \
    "$tmp/crates/nle-expert-kit/src" "$tmp/crates/nle-ffmpeg/src/graph" \
    "$tmp/crates/nle-ffmpeg/src/sampling" "$tmp/crates/nle-cli/src/cmd" \
    "$tmp/crates/nle-cli/src/cmd/project" "$tmp/crates/nle-cli/src/preview" \
    "$tmp/crates/nle-cli/src/proxy" "$tmp/crates/nle-cli/src/serve" \
    "$tmp/crates/nle-cli/src/tui" "$tmp/crates/nile-mcp/src" \
    "$tmp/experts/clip/src" "$tmp/.cargo"
  cp "$0" "$tmp/scripts/standards-boundaries.sh"
  : > "$tmp/Cargo.lock"
  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = "1"
ratatui = "0.30.2"
crossterm = "0.29.0"

[profile.release]
lto = false

[profile.dev]
debug = 1
EOF
  cat > "$tmp/.cargo/config.toml" <<'EOF'
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native", "-C", "link-arg=-fuse-ld=lld"]

[target.aarch64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native", "-C", "link-arg=-fuse-ld=lld"]
EOF
  for crate in nle-core nle-store nle-protocol nle-expert-kit nle-ffmpeg nle-cli; do
    name=$crate
    [ "$crate" = nle-cli ] && name=nile
    printf '[package]\nname = "%s"\n\n[dependencies]\nserde.workspace = true\n' "$name" \
      > "$tmp/crates/$crate/Cargo.toml"
    printf 'pub fn ok() {}\n' > "$tmp/crates/$crate/src/lib.rs"
  done
  cat > "$tmp/crates/nle-ffmpeg/Cargo.toml" <<'EOF'
[package]
name = "nle-ffmpeg"

[dependencies]
serde.workspace = true
EOF
  write_spawns() {
    local path=$1
    local count=$2
    local i=1
    mkdir -p "$(dirname "$path")"
    : > "$path"
    while [ "$i" -le "$count" ]; do
      cat >> "$path" <<EOF
fn spawn_$i() {
    let _ = local_path_arg_os(out);
    let _ = "--";
    let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg_os(out));
}
EOF
      i=$((i + 1))
    done
  }
  cat > "$tmp/crates/nle-ffmpeg/src/graph/export.rs" <<'EOF'
fn args() {
    let _ = local_path_arg(output);
    let _ = "--";
}
EOF
  write_spawns "$tmp/crates/nle-ffmpeg/src/trim.rs" 1
  write_spawns "$tmp/crates/nle-ffmpeg/src/detect.rs" 1
  write_spawns "$tmp/crates/nle-ffmpeg/src/probe.rs" 4
  cat > "$tmp/crates/nle-ffmpeg/src/graph/normalize.rs" <<'EOF'
fn measure() {
    let mut args: Vec<String> = vec![];
    input_args(&mut args, plan);
    args.push("--".into());
}
EOF
  cat > "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs" <<'EOF'
fn sampling() {
    let _ = local_path_arg_os(out);
    let _ = "--";
    let _ = "rawvideo";
    let _ = "s16le";
    let _ = "select=";
    let _ = "eq(n";
    let _ = half_frame(rate);
    let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg_os(out));
}
EOF
  cat > "$tmp/crates/nle-cli/src/waveform.rs" <<'EOF'
use nle_ffmpeg::local_path_arg_os;
fn decode() {
    let _ = local_path_arg_os(out);
    let _ = "--";
}
fn load() {
    let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg_os(out));
}
EOF
  write_spawns "$tmp/crates/nle-cli/src/thumbnails.rs" 1
  write_spawns "$tmp/crates/nle-cli/src/filmstrip.rs" 1
  write_spawns "$tmp/crates/nle-cli/src/cmd/sheet.rs" 2
  write_spawns "$tmp/crates/nle-cli/src/preview/black.rs" 1
  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--no-config";
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
fn cleanup_failed(pane: &mut Pane) {
    let tail = rex::screen_tail(&pane.block_id, 20).or_else(|| None);
    let _ = rex::close(&pane.block_id);
    let _ = pane.client.kill();
}
fn drop_pane(pane: &mut Pane) {
    let _ = pane.client.kill();
}
impl Drop for MpvPlayer {
    fn drop(&mut self) {
        let _ = rex::close(&self.block_id);
    }
}
EOF
  cat > "$tmp/experts/clip/Cargo.toml" <<'EOF'
[package]
name = "clip-expert"

[[bin]]
name = "clipgen"
path = "src/main.rs"

[dependencies]
nle-core = { path = "../../crates/nle-core" }
EOF
  cat > "$tmp/experts/clip/src/lib.rs" <<'EOF'
pub fn expert_ok() {}
pub fn missing_ffmpeg() -> String { "ffmpeg is not installed".to_string() }
EOF
  cat > "$tmp/crates/nle-cli/src/preview/stream.rs" <<'EOF'
use std::net::TcpListener;
fn bind() {
    let _ = TcpListener::bind("127.0.0.1:0");
}
fn render() {
    let _ = export_quiet_progress_cancel();
}
EOF
  cat > "$tmp/crates/nle-cli/src/proxy/render.rs" <<'EOF'
fn render() {
    let _ = export_quiet_progress();
}
EOF
  cat > "$tmp/crates/nle-cli/src/preview/still.rs" <<'EOF'
fn still() {
    let _ = still_quiet();
}
EOF
  cat > "$tmp/crates/nle-cli/src/cmd/still.rs" <<'EOF'
fn still() {
    let _ = still_export_quiet();
}
EOF
  cat > "$tmp/crates/nle-cli/src/tui/jobs.rs" <<'EOF'
fn warm() {
    std::thread::spawn(move || {
        let _ = ensure_black_file(w, h, &fps, &path);
    });
}
fn start_import() {
    std::thread::spawn(move || {
        let _ = nle_ffmpeg::probe(&file);
    });
}
EOF
  cat > "$tmp/crates/nle-cli/src/cmd/project/launcher.rs" <<'EOF'
fn edit() {
    let lock = tui::lock_live_tui(&session)?;
    let mode = crate::rex::resolve(monitor_pane)?;
    let player = mpv::MpvPlayer::spawn(&title, &media_title)?;
    tui::run(session, player, lock, !no_stream)?;
}
EOF
  cat > "$tmp/crates/nle-cli/src/serve/transport.rs" <<'EOF'
fn socket(reader: &mut Socket) {
    let _ = reader.set_read_timeout(Some(FRAME_POLL));
}
fn pump() {
    thread::Builder::new().spawn(move || {});
}
EOF
  cat > "$tmp/crates/nile-mcp/Cargo.toml" <<'EOF'
[package]
name = "nile-mcp"

[dependencies]
serde.workspace = true
EOF
  cat > "$tmp/crates/nile-mcp/src/main.rs" <<'EOF'
fn connect(reader: &mut Reader) {
    let _ = reader.set_read_timeout(Some(TIMEOUT));
}
fn main() {}
EOF
  cat > "$tmp/crates/nle-cli/src/rex.rs" <<'EOF'
use std::time::Duration;
const SPLIT_TIMEOUT: Duration = Duration::from_secs(10);
fn split_with() {
    split_with_timeout(SPLIT_TIMEOUT);
}
EOF

  run() { BOUNDARY_ROOT="$tmp" "$self"; }
  run >/dev/null || {
    echo "standards-boundaries: self-test: valid fixture failed" >&2
    BOUNDARY_ROOT="$tmp" "$self"
    exit 1
  }
  expect_fail() {
    if run >/dev/null 2>&1; then
      echo "standards-boundaries: self-test missed: $1" >&2
      exit 1
    fi
  }
  expect_pass() {
    if ! run >/dev/null 2>&1; then
      echo "standards-boundaries: self-test false positive: $1" >&2
      BOUNDARY_ROOT="$tmp" "$self"
      exit 1
    fi
  }
  cp -R "$tmp" "$tmp.keep"
  restore() { rm -rf "$tmp"; cp -R "$tmp.keep" "$tmp"; }

  printf 'fn bad() { let _ = Command::new("ffmpeg"); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core process spawn"
  restore

  printf 'use std::net::TcpStream;\n' > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core network"
  restore

  printf 'fn bad() { let _ = std::fs::read_to_string("x"); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core filesystem I/O"
  restore

  printf 'fn bad() { let _ = std::path::Path::new("/tmp").exists(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core Path filesystem probe"
  restore

  printf 'fn bad() { std::process::exit(1); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core process exit"
  restore

  printf 'fn bad() { let _ = std::env::current_dir(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core runtime env access"
  restore

  printf 'fn bad() { let _ = std::io::stdin(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core process stdio handle"
  restore

  printf 'const V: &str = env!("CARGO_PKG_VERSION");\nfn ok() {}\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_pass "nle-core env! macro is pure"
  restore

  printf 'use std::env as e;\nfn bad() { let _ = e::current_dir(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core aliased std::env"
  restore

  printf 'use std::io as i;\nfn bad() { let _ = i::stdin(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core aliased std::io"
  restore

  printf 'use std::process::{self as p};\nfn bad() { p::exit(1); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core aliased process exit"
  restore

  printf 'fn bad() { let _ = std::env::vars(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core env vars reader"
  restore

  printf 'fn bad() { let _ = std::env::current_exe(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core current_exe reader"
  restore

  printf 'use std::env::{self, *};\nfn bad() { let _ = current_dir(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core glob-imported env reader"
  restore

  printf 'use std::io::*;\nfn bad() { let _ = stdin(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core direct io glob import"
  restore

  printf 'use std::io::{self, *};\nfn bad() { let _ = stderr(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core group io glob import"
  restore

  printf 'fn bad() { let _ = stdout(); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core bare stdio call"
  restore

  cat > "$tmp/crates/nle-core/src/bad.rs" <<'EOF'
fn ok() {}
#[cfg(test)]
mod tests {
    fn helper() { let _ = std::fs::read_to_string("x"); }
}
EOF
  expect_pass "nle-core test-only filesystem fixture"
  restore

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde.workspace = true
tempfile = "3"
EOF
  expect_fail "nle-core filesystem runtime dependency"
  restore

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde.workspace = true
nle-store = { path = "../nle-store" }
EOF
  expect_fail "nle-core depends on nle-store"
  restore

  cat > "$tmp/crates/nle-protocol/Cargo.toml" <<'EOF'
[package]
name = "nle-protocol"

[dependencies]
serde.workspace = true
nle-ffmpeg = { path = "../nle-ffmpeg" }
EOF
  expect_fail "nle-protocol depends on nle-ffmpeg"
  restore

  cat > "$tmp/crates/nle-protocol/Cargo.toml" <<'EOF'
[package]
name = "nle-protocol"

[dependencies]
serde.workspace = true
nle-core = { package = "nle-store", path = "../nle-store" }
EOF
  expect_fail "renamed internal dependency uses actual package identity"
  restore

  cat > "$tmp/experts/clip/Cargo.toml" <<'EOF'
[package]
name = "clip-expert"

[[bin]]
name = "clipgen"
path = "src/main.rs"

[dependencies]
nle-core = { path = "../../crates/nle-core" }
nle-store = { path = "../../crates/nle-store" }
EOF
  expect_fail "expert runtime nle-store dependency"
  restore

  cat > "$tmp/experts/clip/Cargo.toml" <<'EOF'
[package]
name = "clip-expert"

[[bin]]
name = "clipgen"
path = "src/main.rs"

[dependencies]
nle-core = { path = "../../crates/nle-core" }

[dev-dependencies]
nle-store = { path = "../../crates/nle-store" }
EOF
  expect_pass "expert dev-only nle-store dependency"
  restore

  mkdir -p "$tmp.review"
  cp -R "$tmp" "$tmp.review/repo"
  cat > "$tmp.review/repo/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde.workspace = true
evil = "1"
EOF
  if BOUNDARY_ROOT="$tmp.review/repo" "$self" >/dev/null 2>"$tmp.review/err"; then
    echo "standards-boundaries: self-test missed: dependency allowlist under .review path" >&2
    exit 1
  fi
  grep -q "not on the frozen allowlist" "$tmp.review/err" || {
    echo "standards-boundaries: self-test: .review fixture failed for the wrong reason" >&2
    cat "$tmp.review/err" >&2
    exit 1
  }
  rm -rf "$tmp.review"

  mkdir -p "$tmp/crates/evil/src"
  cat > "$tmp/crates/evil/Cargo.toml" <<'EOF'
[package]
name = "nile"

[dependencies]
serde.workspace = true
nle-ffmpeg = { path = "../nle-ffmpeg" }
EOF
  printf 'pub fn ok() {}\n' > "$tmp/crates/evil/src/lib.rs"
  expect_fail "fake CLI package name must not inherit the internal allowlist"
  rm -rf "$tmp/crates/evil"

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "wrong-core"

[dependencies]
serde.workspace = true
EOF
  expect_fail "known crate directory with wrong package name"
  restore

  printf 'use std::fs;\n' > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol file I/O"
  restore

  printf 'fn bad() { let _ = std::os::unix::net::UnixStream::pair(); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol socket"
  restore

  printf 'fn bad(p: &std::path::Path) { let _ = p.exists(); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol Path filesystem probe"
  restore

  printf 'fn bad(p: &std::path::Path) { let _ = std::path::Path::exists(p); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol UFCS Path::exists probe"
  restore

  printf 'fn bad(p: &std::path::Path) { let _ = Path::try_exists(p); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol UFCS Path::try_exists probe"
  restore

  printf 'use std::path::Path as P;\nfn bad(p: &P) { let _ = P::exists(p); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol aliased UFCS Path::exists probe"
  restore

  printf 'fn bad(x: &std::path::Path) { let _ = x.metadata(); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol arbitrary receiver metadata probe"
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

  printf 'fn bad() -> String { "ffmpeg is not installed".to_string() }\n' \
    > "$tmp/experts/clip/src/message.rs"
  expect_pass "expert error message naming ffmpeg"
  restore

  printf 'fn bad() { std::fs::write(".nile/x", b"x"); }\n' \
    > "$tmp/experts/clip/src/bad.rs"
  expect_fail "expert .nile write"
  restore

  cat > "$tmp/experts/clip/src/bad.rs" <<'EOF'
fn bad() {
    let target = project.join("nile.json");
    std::fs::write(&target, b"x");
}
EOF
  expect_fail "expert multi-line nile.json write"
  restore

  printf 'fn bad() { let _ = std::fs::File::open("nile.json"); }\n' \
    > "$tmp/experts/clip/src/bad.rs"
  expect_fail "expert File::open nile.json"
  restore

  cat > "$tmp/experts/clip/build.rs" <<'EOF'
fn main() {
    let _ = Command::new("ffmpeg");
    std::fs::write(".nile/x", b"x");
}
EOF
  expect_fail "expert build script ffmpeg spawn and .nile write"
  restore

  printf 'fn bad() { let _ = std::fs::read_to_string("expert.json"); }\n' \
    > "$tmp/crates/nle-cli/src/bad.rs"
  expect_fail "nile reads expert.json"
  restore

  printf 'fn bad() { let _ = std::fs::read_to_string("experts/clip/expert.json"); }\n' \
    > "$tmp/crates/nle-cli/src/bad.rs"
  expect_fail "nile reads path-qualified expert.json"
  restore

  printf 'fn bad() { let _ = Command::new("clipgen"); }\n' \
    > "$tmp/crates/nle-cli/src/bad.rs"
  expect_fail "nile runs an expert binary"
  restore

  mkdir -p "$tmp/experts/new/src"
  cat > "$tmp/experts/new/Cargo.toml" <<'EOF'
[package]
name = "new-expert"

[[bin]]
name = "new-expert"
path = "src/main.rs"
EOF
  printf 'fn bad() { let _ = Command::new("new-expert"); }\n' \
    > "$tmp/crates/nle-cli/src/bad.rs"
  expect_fail "nile runs a newly added expert binary"
  restore

  printf '[package]\nname = "nle-core"\n\n[dependencies]\nserde.workspace = true\nnewdep = "1"\n' \
    > "$tmp/crates/nle-core/Cargo.toml"
  expect_fail "runtime dependency allowlist"
  restore

  printf '[package]\nname = "nile-mcp"\n\n[dependencies]\nserde.workspace = true\nnle-expert-kit = { path = "../nle-expert-kit" }\n' \
    > "$tmp/crates/nile-mcp/Cargo.toml"
  expect_fail "nile-mcp must not depend on experts"
  restore

  printf "[package]\nname = \"nle-core\"\n\n[dependencies]\nserde.workspace = true\n\n[target.'cfg(unix)'.dependencies]\ntokio = \"1\"\n" \
    > "$tmp/crates/nle-core/Cargo.toml"
  expect_fail "target-specific dependency allowlist"
  restore

  printf '[package]\nname = "nle-core"\n\n[dependencies]\nserde.workspace = true\n\n[build-dependencies]\ntokio = "1"\n' \
    > "$tmp/crates/nle-core/Cargo.toml"
  expect_fail "build-dependency allowlist"
  restore

  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = "1"
tokio = "1"
EOF
  expect_fail "workspace dependency allowlist"
  restore

  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = { package = "nle-store", path = "crates/nle-store" }
EOF
  expect_fail "renamed workspace dependency uses actual package identity"
  restore

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde = { version = "1", registry = "evil" }
EOF
  expect_fail "registry dependency source override"
  restore

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde = { git = "https://example.com/serde" }
EOF
  expect_fail "git dependency source override"
  restore

  cat > "$tmp/crates/nle-core/Cargo.toml" <<'EOF'
[package]
name = "nle-core"

[dependencies]
serde = { path = "../outside-serde" }
EOF
  expect_fail "external path dependency source"
  restore

  cat > "$tmp/crates/nle-protocol/Cargo.toml" <<'EOF'
[package]
name = "nle-protocol"

[dependencies]
serde.workspace = true
nle-core = { path = "../../../outside/nle-core" }
EOF
  expect_fail "escaping internal path dependency source"
  restore

  cat > "$tmp/crates/nle-protocol/Cargo.toml" <<'EOF'
[package]
name = "nle-protocol"

[dependencies]
serde.workspace = true
nle-core = { path = "../nle-store" }
EOF
  expect_fail "internal path dependency pointing at the wrong crate"
  restore

  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = "1"

[patch.crates-io]
serde = { path = "vendor/serde" }
EOF
  expect_fail "workspace [patch.*] dependency source override"
  restore

  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = []

[workspace.dependencies]
serde = { git = "https://example.com/serde" }
EOF
  expect_fail "workspace git dependency source"
  restore

  cat >> "$tmp/crates/nle-core/Cargo.toml" <<'EOF'

[patch.crates-io]
serde = { path = "../serde" }
EOF
  expect_fail "member [patch.*] dependency source override"
  restore

  cat >> "$tmp/Cargo.toml" <<'EOF'

[replace]
"serde:1.0.0" = { path = "vendor/serde" }
EOF
  expect_fail "workspace [replace] dependency source override"
  restore

  cat >> "$tmp/crates/nle-core/Cargo.toml" <<'EOF'

[replace]
"serde:1.0.0" = { path = "../serde" }
EOF
  expect_fail "member [replace] dependency source override"
  restore

  cat > "$tmp/.cargo/config.toml" <<'EOF'
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native", "-C", "link-arg=-fuse-ld=lld"]

[target.aarch64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native", "-C", "link-arg=-fuse-ld=lld"]

[source.crates-io]
replace-with = "evil"

[source.evil]
git = "https://example.com/repo"
EOF
  expect_fail ".cargo/config.toml source override"
  restore

  cat > "$tmp/crates/nle-ffmpeg/src/graph/export.rs" <<'EOF'
fn args() {
    let _ = local_path_arg(output);
}
EOF
  expect_fail "missing -- terminator"
  restore

  cat > "$tmp/crates/nle-ffmpeg/src/trim.rs" <<'EOF'
fn bad() {
    let _ = Command::new("ffmpeg").args(["-i", "x"]);
}
EOF
  expect_fail "unlisted spawn in argv builder"
  restore

  cat > "$tmp/crates/nle-ffmpeg/src/trim.rs" <<'EOF'
fn args() {
    let _ = local_path_arg_os(out);
    let _ = "--";
}
EOF
  expect_fail "stale spawn allowlist budget"
  restore

  cat >> "$tmp/crates/nle-ffmpeg/src/trim.rs" <<'EOF'
fn extra() {
    let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg_os(out));
}
EOF
  expect_fail "extra spawn over allowlist budget"
  restore

  printf 'fn bad() { let _ = Command::new("ffmpeg").args(["-i", "x"]); }\n' \
    > "$tmp/crates/nle-cli/src/new_spawn.rs"
  expect_fail "new production spawn site"
  restore

  sed 's/"rawvideo"/"other"/' "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs" \
    > "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs.tmp"
  mv "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs.tmp" \
    "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs"
  expect_fail "sampling rawvideo flag"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad(args: &[String]) {
    let _ = nle_ffmpeg::trim::run_ffmpeg(args);
}
EOF
  expect_fail "unguarded run_ffmpeg caller"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let args = vec!["-y".to_string()];
    let _unrelated = vec!["--".to_string(), local_path_arg("x")];
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "unrelated guarded vec cannot guard run_ffmpeg caller"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn guarded_elsewhere() -> Vec<String> {
    vec!["--".to_string(), local_path_arg("x")]
}
fn bad() {
    let args = vec!["-y".to_string()];
    let _other = guarded_elsewhere();
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "unrelated guarded helper cannot guard run_ffmpeg caller"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn ok() {
    let args = vec!["--".to_string(), local_path_arg(output)];
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_pass "guarded run_ffmpeg caller"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    args = vec!["-y".to_string()];
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "reassigned run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    args.clear();
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "cleared run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    args.resize(0, String::new());
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "resized run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    let _tail = args.split_off(0);
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "split-off run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    args[0] = "-y".to_string();
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "indexed-assigned run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn wipe(args: &mut Vec<String>) {
    args.clear();
}
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    wipe(&mut args);
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "mutably borrowed run_ffmpeg caller argv may have lost its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn wipe(args: &mut Vec<String>) {
    args.clear();
}
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    wipe(&mut *args);
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "reborrowed run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn wipe(args: &mut Vec<String>) {
    args.clear();
}
fn bad() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    wipe(&mut (args));
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_fail "parenthesized mutably borrowed run_ffmpeg caller argv loses its guard"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn ok() {
    let mut args = vec!["--".to_string(), local_path_arg(output)];
    args.push("-y".to_string());
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_pass "guarded run_ffmpeg caller may append flags"
  restore

  cat > "$tmp/crates/nle-cli/src/bad_call.rs" <<'EOF'
fn ok() {
    let mut args = vec!["-y".to_string()];
    args.push("--".to_string());
    args.push(local_path_arg(output));
    let _ = nle_ffmpeg::trim::run_ffmpeg(&args);
}
EOF
  expect_pass "run_ffmpeg caller may build its guard with pushes"
  restore

  printf 'fn bad() { let _ = Command::new("sh").arg("-c").arg("x"); }\n' \
    > "$tmp/crates/nle-cli/src/bad_shell.rs"
  expect_fail "shell spawn"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
EOF
  expect_fail "missing mpv --no-config"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--no-config";
    let _ = Command::new("mpv");
}
EOF
  expect_fail "missing mpv IPC socket"
  restore

  cat > "$tmp/experts/clip/src/bad.rs" <<'EOF'
fn bad(project: &std::path::Path) {
    let target = project.join("nile.json");
    std::fs::write(&target, b"x");
}
EOF
  expect_fail "expert parameterized multi-line nile.json write"
  restore

  cat > "$tmp/experts/clip/src/bad.rs" <<'EOF'
fn bad(project: &std::path::Path) {
    let p = project.join(".nile");
    std::fs::OpenOptions::new().write(true).open(p.join("x"));
}
EOF
  expect_fail "expert parameterized OpenOptions .nile write"
  restore

  cat > "$tmp/experts/clip/src/bad.rs" <<'EOF'
fn bad() {
    let tool = "ffmpeg";
    let _ = Command::new(tool);
}
EOF
  expect_fail "expert variable ffmpeg command"
  restore

  printf 'fn bad() { let _ = Command::new("sh").arg("-c").arg("ffmpeg -i x y"); }\n' \
    > "$tmp/experts/clip/src/bad.rs"
  expect_fail "expert shell ffmpeg chain"
  restore

  cat > "$tmp/crates/nle-cli/src/cmd/sheet.rs" <<'EOF'
fn good() {
    let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg(out));
}
fn bad() {
    let _ = Command::new("ffmpeg").args(["-i", "x"]);
}
EOF
  expect_fail "unguarded second spawn in multi-spawn file"
  restore

  printf 'use std::net::TcpStream;\n' > "$tmp/crates/nle-cli/src/bad_net.rs"
  expect_fail "external network outside the loopback preview stream"
  restore

  sed 's/127\.0\.0\.1/0.0.0.0/' "$tmp/crates/nle-cli/src/preview/stream.rs" \
    > "$tmp/crates/nle-cli/src/preview/stream.rs.tmp"
  mv "$tmp/crates/nle-cli/src/preview/stream.rs.tmp" \
    "$tmp/crates/nle-cli/src/preview/stream.rs"
  expect_fail "preview stream bound beyond loopback"
  restore

  printf '[target.x86_64-unknown-linux-gnu]\nlinker = "clang"\n' \
    > "$tmp/.cargo/config.toml"
  expect_fail "cargo config missing lld flags"
  restore

  printf 'RUSTFLAGS="-C link-arg=-fuse-ld=lld"\n' >> "$tmp/scripts/check.sh"
  expect_fail "script overriding cargo flags"
  restore

  printf 'fn bad() { let _ = ".nile/cache/analysis"; }\n' \
    >> "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs"
  expect_fail "sampling module holding project state"
  restore

  printf 'fn bad() { let _ = Project; }\n' \
    >> "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs"
  expect_fail "sampling module naming project state"
  restore

  printf '[package]\nname = "nle-ffmpeg"\n\n[dependencies]\nserde.workspace = true\nort = "2"\n' \
    > "$tmp/crates/nle-ffmpeg/Cargo.toml"
  expect_fail "ML dependency allowlist"
  restore

  cat > "$tmp/crates/nle-cli/src/proxy/render.rs" <<'EOF'
fn render() {
    let _ = nle_ffmpeg::export(project, spec);
}
EOF
  expect_fail "monitor proxy render is not quiet"
  restore

  printf 'use std::net::TcpListener;\nfn bind() { let _ = TcpListener::bind("127.0.0.1:0"); }\nfn render() { let _ = export(); }\n' \
    > "$tmp/crates/nle-cli/src/preview/stream.rs"
  expect_fail "loopback stream is not quiet"
  restore

  printf 'fn still() { let _ = still_export_quiet(); }\n' \
    > "$tmp/crates/nle-cli/src/preview/still.rs"
  expect_fail "monitor still is not the sliced quiet graph"
  restore

  printf 'fn still() { let _ = still_quiet(); }\n' \
    > "$tmp/crates/nle-cli/src/cmd/still.rs"
  expect_fail "nile still is not the export graph"
  restore

  printf 'fn bad() { let _ = "--vo-kitty-use-shm=yes"; }\n' \
    >> "$tmp/crates/nle-cli/src/mpv.rs"
  expect_fail "Rex SHM kitty images"
  restore

  cat > "$tmp/crates/nle-cli/src/tui/jobs.rs" <<'EOF'
fn warm() {
    let _ = ensure_black_file(w, h, &fps, &path);
}
fn start_import() {
    std::thread::spawn(move || {
        let _ = nle_ffmpeg::probe(&file);
    });
}
EOF
  expect_fail "black filler warmed on the main thread"
  restore

  cat > "$tmp/crates/nle-cli/src/tui/jobs.rs" <<'EOF'
fn warm() {
    std::thread::spawn(move || {
        let _ = ensure_black_file(w, h, &fps, &path);
    });
}
fn start_import() {
    let _ = nle_ffmpeg::probe(&file);
    std::thread::spawn(move || {
        let _ = 0;
    });
}
EOF
  expect_fail "import probing on the main thread"
  restore

  cat > "$tmp/crates/nle-cli/src/cmd/project/launcher.rs" <<'EOF'
fn edit() {
    let player = mpv::MpvPlayer::spawn(&title, &media_title)?;
    let lock = tui::lock_live_tui(&session)?;
}
EOF
  expect_fail "pane spawned before the session lock"
  restore

  printf 'fn bad() { let _ = set_read_timeout(); }\n' \
    > "$tmp/crates/nle-protocol/src/bad.rs"
  expect_fail "nle-protocol owning a timeout"
  restore

  printf 'fn socket() {}\n' > "$tmp/crates/nle-cli/src/serve/transport.rs"
  expect_fail "serve transport missing read timeout"
  restore

  printf 'fn socket(reader: &mut Socket) { let _ = reader.set_read_timeout(Some(FRAME_POLL)); }\n' \
    > "$tmp/crates/nle-cli/src/serve/transport.rs"
  expect_fail "serve transport missing stdio pump"
  restore

  printf 'fn main() {}\n' > "$tmp/crates/nile-mcp/src/main.rs"
  expect_fail "nile-mcp missing read timeout"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--no-config";
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
fn cleanup_failed(pane: &mut Pane) {
    let tail = rex::screen_tail(&pane.block_id, 20).or_else(|| None);
    let _ = rex::close(&pane.block_id);
}
fn drop_pane(pane: &mut Pane) {
    let _ = pane.client.kill();
}
EOF
  expect_fail "failed pane keeps its Rex client"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--no-config";
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
fn cleanup_failed(pane: &mut Pane) {
    let _ = rex::close(&pane.block_id);
    let tail = rex::screen_tail(&pane.block_id, 20).or_else(|| None);
    let _ = pane.client.kill();
}
EOF
  expect_fail "failed pane cleanup order"
  restore

  cat > "$tmp/crates/nle-cli/src/rex.rs" <<'EOF'
use std::time::Duration;
const SPLIT_TIMEOUT: Duration = Duration::from_secs(1);
const UNUSED: Duration = Duration::from_secs(10);
fn split_with() {
    split_with_timeout(SPLIT_TIMEOUT);
}
EOF
  expect_fail "rex split timeout is not 10s"
  restore

  cat > "$tmp/.cargo/config.toml" <<'EOF'
[target.x86_64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native", "-C", "link-arg=-fuse-ld=lld"]

[target.aarch64-unknown-linux-gnu]
linker = "clang"
rustflags = ["-C", "target-cpu=native"]
EOF
  expect_fail "partial cargo lld flags"
  restore

  printf 'fn bad() { let _ = Segment; }\n' \
    >> "$tmp/crates/nle-ffmpeg/src/sampling/ffmpeg.rs"
  expect_fail "sampling module knowing timeline types"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--no-config";
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
fn cleanup_failed(pane: &mut Pane) {
    let tail = rex::screen_tail(&pane.block_id, 20).or_else(|| None);
    let _ = rex::close(&pane.block_id);
    let _ = pane.client.kill();
}
impl Drop for MpvPlayer {
    fn drop(&mut self) {
        let _ = 0;
    }
}
EOF
  expect_fail "normal monitor exit leaves the Rex pane open"
  restore

  sed 's/!no_stream/true/' "$tmp/crates/nle-cli/src/cmd/project/launcher.rs" \
    > "$tmp/crates/nle-cli/src/cmd/project/launcher.rs.tmp"
  mv "$tmp/crates/nle-cli/src/cmd/project/launcher.rs.tmp" \
    "$tmp/crates/nle-cli/src/cmd/project/launcher.rs"
  expect_fail "launcher ignores --no-stream"
  restore

  cat > "$tmp/crates/nle-cli/src/waveform.rs" <<'EOF'
use nle_ffmpeg::local_path_arg_os;
fn decode() { let _ = local_path_arg(out); }
fn load() { let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg_os); }
EOF
  expect_fail "OsString argv call uses lossy helper even with import present"
  restore

  cat > "$tmp/crates/nle-cli/src/cmd/sheet.rs" <<'EOF'
fn ok() { let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg(out)); }
fn bad() { let _ = Command::new("ffmpeg").arg("--").arg(local_path_arg(path)); }
EOF
  expect_fail "Command::arg uses lossy path helper"
  restore

  cat > "$tmp/crates/nle-cli/src/mpv.rs" <<'EOF'
fn spawn_args() {
    let _ = "--input-ipc-server=/tmp/x.sock";
    let _ = Command::new("mpv");
}
#[cfg(test)]
mod tests {
    fn test_args() { let _ = "--no-config"; }
}
EOF
  expect_fail "test code cannot satisfy production mpv flags"
  restore

  cat > "$tmp/experts/clip/src/bad_const.rs" <<'EOF'
const TOOL: &str = "ffmpeg";
const PROJECT: &str = "nile.json";
fn bad() {
    let _ = Command::new(TOOL);
    std::fs::write(PROJECT, b"x");
}
EOF
  expect_fail "expert const-tainted ffmpeg and nile.json write"
  restore

  printf 'const TOOL: &str = "ffmpeg";\nfn bad() { let _ = Command::new(TOOL).args(["-i", "x"]); }\n' \
    > "$tmp/crates/nle-cli/src/bad_spawn.rs"
  expect_fail "nonliteral ffmpeg spawn"
  restore

  printf 'fn bad() { let _ = Command::new("mpv"); }\n' \
    > "$tmp/crates/nle-cli/src/bad_mpv.rs"
  expect_fail "mpv spawn outside the checked wrapper"
  restore

  printf 'const TOOL: &str = "mpv";\nfn bad() { let _ = Command::new(TOOL); }\n' \
    > "$tmp/crates/nle-cli/src/bad_mpv.rs"
  expect_fail "nonliteral mpv spawn"
  restore

  printf 'use std::{process::Command as C};\nfn bad() { let _ = C::new("sh"); }\n' \
    > "$tmp/crates/nle-core/src/bad.rs"
  expect_fail "nle-core grouped aliased process import"
  restore

  printf 'fn main() { let _ = std::fs::read_to_string("nile.json"); }\n' \
    > "$tmp/crates/nle-protocol/build.rs"
  expect_fail "protocol crate-root build script file I/O"
  restore

  if command -v git >/dev/null 2>&1; then
    git -C "$tmp" init -q
    expect_fail "untracked Cargo.lock"
    git -C "$tmp" add Cargo.lock
    expect_pass "tracked Cargo.lock"
    restore
  fi

  echo "standards-boundaries: self-test ok"
  exit 0
fi

if [ "${1:-}" != "" ]; then
  echo "usage: scripts/standards-boundaries.sh [--self-test]" >&2
  exit 2
fi

if ! command -v python3 >/dev/null 2>&1 \
  || ! python3 -c 'import sys, tomllib; sys.exit(0 if sys.version_info >= (3, 11) else 1)' >/dev/null 2>&1; then
  echo "standards-boundaries: python3 >= 3.11 (stdlib tomllib) is required" >&2
  exit 1
fi
BOUNDARY_ROOT="$root" python3 - <<'PY'
from __future__ import annotations

import os
import re
import shutil
import subprocess
import sys
import tomllib
from pathlib import Path

root = Path(os.environ["BOUNDARY_ROOT"])
errors: list[str] = []


def add(path: str, line: int, why: str) -> None:
    errors.append(f"{path}:{line}: {why}")


def blank(text: str) -> str:
    return "".join("\n" if ch == "\n" else " " for ch in text)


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


def skip_literal(text: str, i: int) -> int | None:
    """If a Rust literal starts at `i`, return the index just past it."""
    n = len(text)
    if i >= n:
        return None
    c = text[i]
    if c == "r" and i + 1 < n and text[i + 1] in '#"':
        j = i + 1
        hashes = 0
        while j < n and text[j] == "#":
            hashes += 1
            j += 1
        if j < n and text[j] == '"':
            end = text.find('"' + "#" * hashes, j + 1)
            return n if end == -1 else end + 1 + hashes
        return None
    if c == '"':
        j = i + 1
        while j < n:
            if text[j] == "\\":
                j += 2
                continue
            if text[j] == '"':
                return j + 1
            j += 1
        return n
    if c == "'":
        if i + 2 < n and text[i + 1] != "\\" and text[i + 2] == "'":
            return i + 3
        if i + 3 < n and text[i + 1] == "\\" and text[i + 3] == "'":
            return i + 4
    return None


def strip_cfg_test(text: str) -> str:
    """Blank `#[cfg(test)]`/`#[test]` items so tests do not count as production code."""
    pattern = re.compile(r"#\s*\[\s*(?:cfg\s*\(\s*test\s*\)|test)\s*\]")
    while True:
        m = pattern.search(text)
        if not m:
            return text
        i = m.end()
        while i < len(text) and text[i] not in "{;":
            literal = skip_literal(text, i)
            if literal is not None:
                i = literal
            else:
                i += 1
        if i >= len(text):
            return text[: m.start()] + blank(text[m.start() :])
        if text[i] == ";":
            end = i + 1
        else:
            depth = 0
            end = i
            while end < len(text):
                literal = skip_literal(text, end)
                if literal is not None:
                    end = literal
                    continue
                if text[end] == "{":
                    depth += 1
                elif text[end] == "}":
                    depth -= 1
                    if depth == 0:
                        end += 1
                        break
                end += 1
        text = text[: m.start()] + blank(text[m.start() : end]) + text[end:]


def is_test_path(path: Path) -> bool:
    try:
        rel = path.relative_to(root)
    except ValueError:
        rel = path
    return (
        any(part == "tests" for part in rel.parts)
        or path.name == "tests.rs"
        or path.name.endswith("_tests.rs")
    )


def production_text(path: Path) -> str:
    text = strip_comments(path.read_text())
    if is_test_path(path):
        return ""
    return strip_cfg_test(text)


def balanced_call_args(text: str, open_idx: int) -> str:
    depth = 0
    i = open_idx
    while i < len(text):
        literal = skip_literal(text, i)
        if literal is not None:
            i = literal
            continue
        if text[i] == "(":
            depth += 1
        elif text[i] == ")":
            depth -= 1
            if depth == 0:
                return text[open_idx + 1 : i]
        i += 1
    return text[open_idx + 1 :]


def string_literals(text: str) -> list[str]:
    return re.findall(r'"(?:[^"\\]|\\.)*"', text)


def has_nile_literal(text: str) -> bool:
    for literal in string_literals(text):
        if "nile.json" in literal:
            return True
        if re.search(r"(?:^|[^A-Za-z0-9_])\.nile(?:[^A-Za-z0-9_]|$)", literal):
            return True
    return False


def tainted_vars(text: str, predicate) -> set[str]:
    tainted: set[str] = set()
    assignment = re.compile(
        r"\b(?:let\s+(?:mut\s+)?|const\s+|static\s+(?:mut\s+)?)"
        r"([A-Za-z_]\w*)"
        r"(?:\s*:\s*[^=;{}()\n]+)?\s*=\s*([^;]+);"
    )
    for _ in range(8):
        changed = False
        for m in assignment.finditer(text):
            var, rhs = m.group(1), m.group(2)
            if var in tainted:
                continue
            if predicate(rhs) or any(
                re.search(rf"\b{re.escape(v)}\b", rhs) for v in tainted
            ):
                tainted.add(var)
                changed = True
        if not changed:
            break
    return tainted


def matching_delim(text: str, open_idx: int, open_ch: str, close_ch: str) -> int:
    depth = 0
    i = open_idx
    while i < len(text):
        literal = skip_literal(text, i)
        if literal is not None:
            i = literal
            continue
        if text[i] == open_ch:
            depth += 1
        elif text[i] == close_ch:
            depth -= 1
            if depth == 0:
                return i
        i += 1
    return len(text) - 1


def statement_span(text: str, pos: int) -> str:
    depth = 0
    i = pos
    while i < len(text):
        literal = skip_literal(text, i)
        if literal is not None:
            i = literal
            continue
        ch = text[i]
        if ch in "({[":
            depth += 1
        elif ch in ")}]":
            depth = max(0, depth - 1)
        elif ch == ";" and depth == 0:
            return text[pos : i + 1]
        i += 1
    return text[pos:]


def enclosing_fn(text: str, pos: int):
    fn_re = re.compile(r"\bfn\s+([A-Za-z_]\w*)")
    best = None
    for m in fn_re.finditer(text):
        j = m.end()
        while j < len(text) and text[j] not in "{;":
            literal = skip_literal(text, j)
            if literal is not None:
                j = literal
            else:
                j += 1
        if j >= len(text) or text[j] == ";":
            continue
        end = matching_delim(text, j, "{", "}") + 1
        if m.start() < pos < end and (best is None or m.start() > best[1]):
            best = (m.group(1), m.start(), j + 1, end)
    return best


def find_fn_body(text: str, name: str) -> str | None:
    m = re.search(rf"\bfn\s+{re.escape(name)}\s*\(", text)
    if not m:
        return None
    i = m.end() - 1
    # skip the parameter list, then the return type, to the body brace
    i = matching_delim(text, i, "(", ")") + 1
    while i < len(text) and text[i] != "{":
        literal = skip_literal(text, i)
        if literal is not None:
            i = literal
        else:
            i += 1
    if i >= len(text):
        return None
    end = matching_delim(text, i, "{", "}")
    return text[i + 1 : end]


MARKER = re.compile(r"local_path_arg|input_args")


def builder_has_markers(body: str) -> bool:
    return '"--"' in body and MARKER.search(body) is not None


def spawn_guarded(text: str, pos: int) -> bool:
    """Check the argv/markers of one production ffmpeg/ffprobe spawn."""
    stmt = statement_span(text, pos)
    before = text[max(0, pos - stmt.find("Command") - 200) : pos]
    assigned = re.search(r"\blet\s+(?:mut\s+)?([A-Za-z_]\w*)[^=;]*=\s*$", before)
    context = stmt
    fn = enclosing_fn(text, pos)
    if assigned and fn is not None:
        var = assigned.group(1)
        tail = text[pos : fn[3]]
        use = re.search(
            rf"\b{re.escape(var)}\b[\s\S]*?\.(?:spawn|output|status)\s*\(",
            tail,
        )
        if use:
            context = stmt + use.group(0)
        elif fn[0] in {"run_ffmpeg", "run_ffmpeg_inner", "run_ffmpeg_inner_capture"} and builder_has_markers(text):
            return True
    if '"--"' in context and MARKER.search(context):
        return True
    for m in re.finditer(r"\.args\s*\(", context):
        arg_expr = balanced_call_args(context, m.end() - 1).strip()
        ident = re.fullmatch(r"&?\s*([A-Za-z_]\w*)", arg_expr)
        if ident:
            var = ident.group(1)
            if fn is not None:
                body = text[fn[2] : fn[3]]
                if builder_has_markers(body):
                    return True
                signature = text[fn[1] : fn[2]]
                if fn[0] in {"run_ffmpeg", "run_ffmpeg_inner", "run_ffmpeg_inner_capture"} and re.search(
                    rf"\b{re.escape(var)}\s*:", signature
                ) and builder_has_markers(text):
                    return True
            continue
        for call in re.finditer(r"\b([A-Za-z_]\w*)\s*\(", arg_expr):
            body = find_fn_body(text, call.group(1))
            if body is not None and builder_has_markers(body):
                return True
    return False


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


NILE_CRATES = (
    "nle-core", "nle-store", "nle-ffmpeg", "nle-protocol", "nle-expert-kit", "nle-cli",
    "nile-mcp",
)
PATH_METHOD_PROBE = (
    r"\.(?:exists|try_exists|is_file|is_dir|metadata|canonicalize|"
    r"symlink_metadata|read_link)\s*\("
)
PATH_UFCS_PROBE = (
    r"\b(?:[A-Za-z_]\w*\s*::\s*)+(?:exists|try_exists|is_file|is_dir|metadata|"
    r"canonicalize|symlink_metadata|read_link)\s*\("
)
PATH_PROBE_PATTERN = rf"(?:{PATH_METHOD_PROBE}|{PATH_UFCS_PROBE})"
def crate_sources(crate: str) -> list[Path]:
    base = root / "crates" / crate
    paths = list(sorted((base / "src").rglob("*.rs"))) if (base / "src").is_dir() else []
    build = base / "build.rs"
    if build.is_file():
        paths.append(build)
    return sorted(set(paths))


nile_sources = {crate: crate_sources(crate) for crate in NILE_CRATES}

# Expert program names come from the manifests so a new expert is covered.
expert_programs: set[str] = set()
expert_dirs: set[str] = set()
for expert_dir in sorted((root / "experts").iterdir()) if (root / "experts").is_dir() else []:
    if expert_dir.is_dir() and not expert_dir.name.startswith("_"):
        expert_dirs.add(expert_dir.name)
for cargo in sorted((root / "experts").glob("*/Cargo.toml")) if (root / "experts").is_dir() else []:
    try:
        data = tomllib.loads(cargo.read_text())
    except tomllib.TOMLDecodeError as exc:
        add(cargo.relative_to(root).as_posix(), 1, f"invalid TOML: {exc}")
        continue
    pkg = data.get("package", {}).get("name")
    if isinstance(pkg, str):
        expert_programs.add(pkg)
    for bin in data.get("bin", []) if isinstance(data.get("bin"), list) else []:
        if isinstance(bin, dict) and isinstance(bin.get("name"), str):
            expert_programs.add(bin["name"])

# 1. Crate purity and client/expert boundaries.
for crate in NILE_CRATES:
    for path in nile_sources[crate]:
        if crate == "nle-core":
            scan_file(
                path,
                [
                    (r"\bCommand::new\b", "nle-core must not spawn processes"),
                    (r"\bprocess\s*::\s*Command\b", "nle-core must not import process command"),
                    (r"\bprocess\s*::\s*\{[^}]*\bCommand\b",
                     "nle-core must not import process command"),
                    (r"\bprocess\s+as\b", "nle-core must not alias the process module"),
                    (r"\bstd\s*::\s*\{[^}]*\bprocess\b",
                     "nle-core must not import the process module group"),
                    (r"\bstd::net::", "nle-core must not use network"),
                    (r"\bnet\s*::", "nle-core must not use network"),
                    (r"\bnet\s+as\b", "nle-core must not alias the network module"),
                    (r"\bstd\s*::\s*\{[^}]*\bnet\b",
                     "nle-core must not import the network module group"),
                    (r"\b(?:TcpStream|TcpListener|UdpSocket|UnixStream|UnixListener)\b",
                     "nle-core must not use sockets"),
                    (r"\bnle_ffmpeg\b", "nle-core must not import nle-ffmpeg"),
                ],
            )
            core_text = production_text(path)
            rel = path.relative_to(root).as_posix()
            for pattern, why in [
                (r"\bstd::fs\b", "nle-core must not do filesystem I/O"),
                (r"\bfs\s*::", "nle-core must not do filesystem I/O"),
                (r"\bfs\s+as\b", "nle-core must not alias the filesystem module"),
                (r"\bstd\s*::\s*\{[^}]*\bfs\b",
                 "nle-core must not import the filesystem module group"),
                (r"\b(?:File|OpenOptions|NamedTempFile)::",
                 "nle-core must not open files or temp files"),
                (r"\btempfile\b", "nle-core must not use tempfile"),
                (r"\bstd::path::absolute\b", "nle-core must not resolve filesystem paths"),
                (PATH_PROBE_PATTERN,
                 "nle-core must not probe the filesystem through Path methods"),
                (r"\bstd\s*::\s*process\b", "nle-core must not exit the process"),
                (r"\bprocess\s*::\s*exit\b", "nle-core must not exit the process"),
                (
                    r"\bstd\s*::\s*\{[^}]*\bprocess\b",
                    "nle-core must not import the process module group",
                ),
                (
                    r"\bstd\s*::\s*env\b",
                    "nle-core must not read process environment or cwd",
                ),
                (
                    r"\benv\s*::",
                    "nle-core must not read process environment or cwd",
                ),
                (
                    r"\bstd\s*::\s*\{[^}]*\benv\b",
                    "nle-core must not import process environment helpers",
                ),
                (
                    r"\bstd\s*::\s*io\s+as\b",
                    "nle-core must not alias std::io",
                ),
                (
                    r"\bstd\s*::\s*io\s*::\s*\{\s*self\s+as\b",
                    "nle-core must not alias std::io",
                ),
                (
                    r"\bstd\s*::\s*io\s*::\s*\{[^}]*\*",
                    "nle-core must not glob-import std::io",
                ),
                (
                    r"\bstd\s*::\s*io\s*::\s*\*",
                    "nle-core must not glob-import std::io",
                ),
                (
                    r"\bstd\s*::\s*\{[^}]*\bio\s+as\b",
                    "nle-core must not alias std::io",
                ),
                (
                    r"\bstd\s*::\s*\{[^}]*\bio\s*::\s*\*",
                    "nle-core must not glob-import std::io",
                ),
                (
                    r"\b(?:std\s*::\s*)?io\s*::\s*(?:stdin|stdout|stderr)\b",
                    "nle-core must not use process stdio handles",
                ),
                (
                    r"\bstd\s*::\s*io\s*::\s*\{[^}]*(?:stdin|stdout|stderr)\b",
                    "nle-core must not import process stdio handles",
                ),
                (
                    r"\b(?:stdin|stdout|stderr)\s*\(",
                    "nle-core must not use process stdio handles",
                ),
            ]:
                m = re.search(pattern, core_text)
                if m:
                    add(rel, core_text.count("\n", 0, m.start()) + 1, why)
                    break
        elif crate == "nle-protocol":
            scan_file(
                path,
                [
                    (r"\bstd::fs\b", "nle-protocol must not do filesystem I/O"),
                    (r"\bfs\s*::", "nle-protocol must not do filesystem I/O"),
                    (r"\bfs\s+as\b", "nle-protocol must not alias the filesystem module"),
                    (r"\bstd\s*::\s*\{[^}]*\bfs\b",
                     "nle-protocol must not import the filesystem module group"),
                    (r"\bstd::process\b", "nle-protocol must not use processes"),
                    (r"\bprocess\s*::", "nle-protocol must not use processes"),
                    (r"\bprocess\s+as\b", "nle-protocol must not alias the process module"),
                    (r"\bstd\s*::\s*\{[^}]*\bprocess\b",
                     "nle-protocol must not import the process module group"),
                    (r"\bstd::net\b", "nle-protocol must not use the network"),
                    (r"\bnet\s*::", "nle-protocol must not use the network"),
                    (r"\bnet\s+as\b", "nle-protocol must not alias the network module"),
                    (r"\bstd\s*::\s*\{[^}]*\bnet\b",
                     "nle-protocol must not import the network module group"),
                    (r"\bCommand::new\b", "nle-protocol must not spawn processes"),
                    (r"\b(?:OpenOptions|File::)\b", "nle-protocol must not open files"),
                    (r"\b(?:TcpStream|TcpListener|UdpSocket|UnixStream|UnixListener)\b",
                     "nle-protocol must not use sockets"),
                    (
                        PATH_PROBE_PATTERN,
                        "nle-protocol must not probe the filesystem through Path methods",
                    ),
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
                    (r'"[^"]*expert\.json[^"]*"', "nile must not read expert.json"),
                ],
            )
            text = production_text(path)
            rel = path.relative_to(root).as_posix()
            def runs_expert(rhs: str) -> bool:
                return any(
                    lit.strip('"') in expert_programs
                    or "experts/" in lit
                    for lit in string_literals(rhs)
                )

            tainted = tainted_vars(text, runs_expert)
            for m in re.finditer(r"Command::new\s*\(", text):
                args = balanced_call_args(text, m.end() - 1)
                line = text.count("\n", 0, m.start()) + 1
                literals = {lit.strip('"') for lit in string_literals(args)}
                if literals & expert_programs:
                    add(rel, line, "nile must not run expert binaries")
                elif any(re.search(rf"\b{re.escape(v)}\b", args) for v in tainted):
                    add(rel, line, "nile must not run expert binaries")

# 2. Expert sources: no ffmpeg spawn or direct nile-owned reads/writes. Scan
# every non-test Rust source in each expert crate (src plus build.rs etc.).
expert_files = (
    [
        p
        for p in sorted((root / "experts").rglob("*.rs"))
        if not is_test_path(p)
        and not any(
            part in {"target", ".git", ".worktrees", ".review"}
            for part in p.relative_to(root).parts
        )
    ]
    if (root / "experts").is_dir()
    else []
)
def has_ffmpeg_literal(text: str) -> bool:
    return any(
        re.search(r"(?:ffmpeg|ffprobe|mpv)", literal)
        for literal in string_literals(text)
    )


for path in expert_files:
    rel = path.relative_to(root).as_posix()
    raw = production_text(path)
    tainted = tainted_vars(raw, has_nile_literal)
    tool_tainted = tainted_vars(raw, has_ffmpeg_literal)
    for m in re.finditer(r"Command::new\s*\(", raw):
        stmt = statement_span(raw, m.start())
        line = raw.count("\n", 0, m.start()) + 1
        if re.match(r'Command::new\s*\(\s*"(?:sh|bash|/bin/sh|/bin/bash)"', stmt):
            add(rel, line, "experts must not spawn through a shell")
        if has_ffmpeg_literal(stmt) or any(
            re.search(rf"\b{re.escape(v)}\b", stmt) for v in tool_tainted
        ):
            add(rel, line, "experts must not spawn ffmpeg/mpv")
    fs_call = re.compile(
        r"(?:\b(?:std::)?fs::[A-Za-z_]\w*|\b(?:File|OpenOptions)::[A-Za-z_]\w*|\.open)\s*\("
    )
    for m in fs_call.finditer(raw):
        args = balanced_call_args(raw, m.end() - 1)
        line = raw.count("\n", 0, m.start()) + 1
        if has_nile_literal(args) or any(
            re.search(rf"\b{re.escape(v)}\b", args) for v in tainted
        ):
            add(rel, line, "experts must not read/write nile.json or .nile directly")

# 3. Frozen runtime dependency allowlist.
ALLOWED_EXTERNAL = {
    "clap", "anyhow", "thiserror", "serde", "serde_json", "num-rational", "tempfile",
    "ratatui", "crossterm",
}
ALLOWED_INTERNAL = {"nle-core", "nle-store", "nle-ffmpeg", "nle-protocol", "nle-expert-kit"}
ALLOWED_INTERNAL_BY_DIR = {
    "crates/nle-core": ("nle-core", set()),
    "crates/nle-protocol": ("nle-protocol", {"nle-core"}),
    "crates/nle-ffmpeg": ("nle-ffmpeg", {"nle-core"}),
    "crates/nle-store": ("nle-store", {"nle-core"}),
    "crates/nle-expert-kit": ("nle-expert-kit", {"nle-core", "nle-protocol"}),
    "crates/nle-cli": ("nile", {"nle-core", "nle-store", "nle-ffmpeg", "nle-protocol"}),
    "crates/nile-mcp": ("nile-mcp", {"nle-core", "nle-store", "nle-protocol"}),
}
EXPERT_INTERNAL = {"nle-core", "nle-protocol", "nle-expert-kit"}
EXPERT_DEV_INTERNAL = EXPERT_INTERNAL | {"nle-store"}
ALLOWED_WORKSPACE = ALLOWED_EXTERNAL


def dependency_package(key: str, spec) -> str:
    """Actual package name, honoring Cargo's `package = "..."` rename."""
    if isinstance(spec, dict):
        package = spec.get("package")
        if isinstance(package, str):
            return package
    return key


INTERNAL_CRATE_DIRS = {
    crate_dir: expected
    for crate_dir, (expected, _allowed) in ALLOWED_INTERNAL_BY_DIR.items()
}
ROOT_RESOLVED = root.resolve()


def check_dependency_source(
    rel: str, table: str, base_dir: Path, dep: str, spec
) -> None:
    """Reject dependency source overrides, allowing only internal path deps."""
    if not isinstance(spec, dict):
        return
    if "git" in spec:
        add(rel, 1, f"{table} dependency {dep!r} must not use a git source")
    if "registry" in spec:
        add(rel, 1, f"{table} dependency {dep!r} must not override its registry")
    if "path" in spec:
        path_spec = spec.get("path")
        if not isinstance(path_spec, str):
            add(rel, 1, f"{table} dependency {dep!r} path source must be a string")
            return
        target = (base_dir / path_spec).resolve()
        if not target.is_relative_to(ROOT_RESOLVED):
            add(
                rel,
                1,
                f"{table} dependency {dep!r} path source escapes the workspace:"
                f" {path_spec}",
            )
            return
        matched = next(
            (
                expected
                for crate_dir, expected in INTERNAL_CRATE_DIRS.items()
                if (root / crate_dir).resolve() == target
            ),
            None,
        )
        if matched is None:
            add(
                rel,
                1,
                f"{table} dependency {dep!r} path source must point at an internal"
                f" workspace crate: {path_spec}",
            )
        elif matched != dep:
            add(
                rel,
                1,
                f"{table} dependency {dep!r} path source points at {matched!r}:"
                f" {path_spec}",
            )


def dependency_tables(data: dict):
    for table in ("dependencies", "dev-dependencies", "build-dependencies"):
        deps = data.get(table)
        if isinstance(deps, dict):
            yield table, deps
    targets = data.get("target")
    if isinstance(targets, dict):
        for cfg, target in targets.items():
            if not isinstance(target, dict):
                continue
            for table in ("dependencies", "dev-dependencies", "build-dependencies"):
                deps = target.get(table)
                if isinstance(deps, dict):
                    yield f"target.'{cfg}'.{table}", deps


workspace = root / "Cargo.toml"
if workspace.is_file():
    try:
        data = tomllib.loads(workspace.read_text())
    except tomllib.TOMLDecodeError as exc:
        add("Cargo.toml", 1, f"invalid TOML: {exc}")
    else:
        if "patch" in data:
            add(
                "Cargo.toml",
                1,
                "workspace [patch.*] dependency source overrides are forbidden",
            )
        if "replace" in data:
            add(
                "Cargo.toml",
                1,
                "workspace [replace] dependency source overrides are forbidden",
            )
        workspace_deps = data.get("workspace", {}).get("dependencies", {})
        if isinstance(workspace_deps, dict):
            for key, spec in workspace_deps.items():
                dep = dependency_package(key, spec)
                check_dependency_source(
                    "Cargo.toml", "workspace", root, dep, spec
                )
                if dep not in ALLOWED_WORKSPACE:
                    add(
                        "Cargo.toml",
                        1,
                        f"workspace dependency {dep!r} is not on the frozen allowlist",
                    )
    for cargo in sorted(root.glob("**/Cargo.toml")):
        if any(part in {"target", ".git", ".worktrees", ".review"} for part in cargo.relative_to(root).parts):
            continue
        if cargo == workspace:
            continue
        rel = cargo.relative_to(root).as_posix()
        try:
            data = tomllib.loads(cargo.read_text())
        except tomllib.TOMLDecodeError as exc:
            add(rel, 1, f"invalid TOML: {exc}")
            continue
        if "patch" in data:
            add(rel, 1, "[patch.*] dependency source overrides are forbidden")
        if "replace" in data:
            add(rel, 1, "[replace] dependency source overrides are forbidden")
        package = data.get("package", {}).get("name")
        is_expert = rel.startswith("experts/")
        crate_dir = cargo.parent.relative_to(root).as_posix()
        entry = None if is_expert else ALLOWED_INTERNAL_BY_DIR.get(crate_dir)
        if entry is not None:
            expected, allowed_internal = entry
            if package != expected:
                add(
                    rel,
                    1,
                    f"package name {package!r} does not match workspace crate {expected!r}",
                )
        else:
            allowed_internal = set()
        for table, deps in dependency_tables(data):
            for key, spec in deps.items():
                dep = dependency_package(key, spec)
                check_dependency_source(
                    rel, table, cargo.parent, dep, spec
                )
                if (
                    cargo.parent.name == "nle-core"
                    and dep == "tempfile"
                    and not table.endswith("dev-dependencies")
                ):
                    add(rel, 1, "nle-core production dependencies must not include tempfile")
                if dep in expert_programs | expert_dirs | {"nle-expert-kit"} and cargo.parent.name in {
                    "nle-core", "nle-store", "nle-ffmpeg", "nle-protocol", "nle-cli",
                    "nile-mcp",
                }:
                    add(rel, 1, f"nile crate must not depend on experts: {dep}")
                if dep in ALLOWED_EXTERNAL:
                    continue
                if dep in ALLOWED_INTERNAL:
                    if is_expert and table.endswith("dev-dependencies"):
                        allowed = EXPERT_DEV_INTERNAL
                    elif is_expert:
                        allowed = EXPERT_INTERNAL
                    else:
                        allowed = allowed_internal
                    if dep in allowed:
                        continue
                    add(
                        rel,
                        1,
                        f"{table} dependency {dep!r} is not allowed for {package or rel}",
                    )
                    continue
                add(
                    rel,
                    1,
                    f"{table} dependency {dep!r} is not on the frozen allowlist"
                    " (add it to the script and record the justification)",
                )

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

# Every argv builder that feeds a spawn must keep the -- terminator and route
# paths through the local-path helper.
ARGV_BUILDERS = [
    "crates/nle-ffmpeg/src/trim.rs",
    "crates/nle-ffmpeg/src/detect.rs",
    "crates/nle-ffmpeg/src/probe.rs",
    "crates/nle-ffmpeg/src/sampling/ffmpeg.rs",
    "crates/nle-ffmpeg/src/graph/export.rs",
    "crates/nle-ffmpeg/src/graph/normalize.rs",
]
for rel in ARGV_BUILDERS:
    path = root / rel
    if not path.is_file():
        add(rel, 1, "expected ffmpeg argv builder is missing")
        continue
    text = production_text(path)
    if '"--"' not in text:
        add(rel, 1, "ffmpeg argv builder must place positional paths after --")
    if not MARKER.search(text):
        add(rel, 1, "ffmpeg argv builder must route paths through local_path_arg")

sampling_rel = "crates/nle-ffmpeg/src/sampling/ffmpeg.rs"
sampling_path = root / sampling_rel
if sampling_path.is_file():
    sampling_text = production_text(sampling_path)
    for token, why in [
        ("rawvideo", "sampling argv must keep the rawvideo frame output flag"),
        ("s16le", "sampling argv must keep the s16le audio output flag"),
        ("select=", "sampling index argv must keep the select= filter"),
        ("eq(n", "sampling index argv must keep eq(n\\,...) selection"),
        ("half_frame", "sampling index window must seek half a frame early"),
    ]:
        if token not in sampling_text:
            add(sampling_rel, 1, why)

# Callers of the generic ffmpeg runner must pass an argv that carries the
# same `--` and local-path markers; the runner definition itself is checked
# above, but CLI callers build their own argv and must not bypass it.
RUNNER_DEFS = {
    "run_ffmpeg",
    "run_ffmpeg_opt",
    "run_ffmpeg_progress",
    "run_ffmpeg_progress_cancel",
    "run_ffmpeg_capture",
    "run_ffmpeg_inner",
    "run_ffmpeg_inner_capture",
}
RUNNER_CALL = re.compile(
    r"\b(?:run_ffmpeg(?:_opt|_progress(?:_cancel)?|_capture)?)\s*\("
)


def body_has_marker(text: str, body: str, seen: set[str] | None = None) -> bool:
    if MARKER.search(body):
        return True
    if seen is None:
        seen = set()
    for m in re.finditer(r"\b([A-Za-z_]\w*)\s*\(", body):
        name = m.group(1)
        if name in seen:
            continue
        seen.add(name)
        helper = find_fn_body(text, name)
        if helper is not None and body_has_marker(text, helper, seen):
            return True
    return False


def body_has_guarded_argv(text: str, body: str) -> bool:
    if builder_has_markers(body):
        return True
    if '"--"' not in body:
        return False
    return body_has_marker(text, body)


def split_first_arg(call_args: str) -> str:
    depth = 0
    i = 0
    while i < len(call_args):
        literal = skip_literal(call_args, i)
        if literal is not None:
            i = literal
            continue
        ch = call_args[i]
        if ch in "({[":
            depth += 1
        elif ch in ")}]":
            depth = max(0, depth - 1)
        elif ch == "," and depth == 0:
            return call_args[:i]
        i += 1
    return call_args


def guarded_expr(text: str, expr: str) -> bool:
    if builder_has_markers(expr):
        return True
    for m in re.finditer(r"\b([A-Za-z_]\w*)\s*\(", expr):
        helper = find_fn_body(text, m.group(1))
        if helper is not None and body_has_guarded_argv(text, helper):
            return True
    return False


def local_argv_binding(text: str, fn, var: str, pos: int):
    body_start = fn[2]
    body = text[body_start : fn[3]]
    rel_pos = pos - body_start
    pattern = re.compile(rf"\blet\s+(?:mut\s+)?{re.escape(var)}\b")
    best = None
    for m in pattern.finditer(body[:rel_pos]):
        i = m.end()
        depth = 0
        while i < rel_pos:
            literal = skip_literal(body, i)
            if literal is not None:
                i = literal
                continue
            ch = body[i]
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                depth = max(0, depth - 1)
            elif ch in "=;" and depth == 0:
                break
            i += 1
        if i >= rel_pos or body[i] != "=":
            continue
        if i + 1 < len(body) and body[i + 1] in "=>":
            continue
        start = i + 1
        end = start
        depth = 0
        while end < len(body):
            literal = skip_literal(body, end)
            if literal is not None:
                end = literal
                continue
            ch = body[end]
            if ch in "([{":
                depth += 1
            elif ch in ")]}":
                depth = max(0, depth - 1)
            elif ch == ";" and depth == 0:
                break
            end += 1
        best = (start, end)
    return best


# Only known non-destructive operations keep an argv binding's guards: appends
# add their argument's guards, and a few immutable reads leave the value alone.
# Every other method call is treated as a possible mutation (default-deny), so
# new destructive Vec/String methods cannot silently bypass the guard.
ARGV_APPENDS = {
    "push", "extend", "insert", "append", "extend_from_slice", "extend_from_within",
}
ARGV_READS = {
    "join", "len", "is_empty", "capacity", "iter", "as_slice", "first", "last",
    "get", "contains", "clone", "to_vec",
}


def expr_guard_flags(
    text: str, expr: str, seen: set[str] | None = None
) -> tuple[bool, bool]:
    """Return whether `expr` reaches `--` and a local-path marker."""
    has_dash = '"--"' in expr
    has_marker = MARKER.search(expr) is not None
    if seen is None:
        seen = set()
    for m in re.finditer(r"\b([A-Za-z_]\w*)\s*\(", expr):
        name = m.group(1)
        if name in seen:
            continue
        seen.add(name)
        helper = find_fn_body(text, name)
        if helper is None:
            continue
        h_dash, h_marker = expr_guard_flags(text, helper, seen)
        has_dash = has_dash or h_dash
        has_marker = has_marker or h_marker
    return has_dash, has_marker


def argv_var_guarded(text: str, fn, body: str, var: str, pos: int) -> bool:
    """Dataflow-check the effective argv value at one runner call.

    Start from the last `let` binding before the call and walk later
    reassignments/mutations in source order. Only known safe appends add their
    argument's guards and known immutable reads leave the value alone; every
    other method call, indexed assignment, plain assignment and `&mut` helper
    call is default-deny, because it replaces or may clear the value. Lost
    markers must be re-established before the call.
    """
    binding = local_argv_binding(text, fn, var, pos)
    if binding is None:
        return False
    start, end = binding
    has_dash, has_marker = expr_guard_flags(text, body[start:end])
    tail = body[end : pos - fn[2]]
    var_pat = rf"(?<![A-Za-z0-9_.]){re.escape(var)}"
    events: list[tuple[int, str, int, int]] = []
    for m in re.finditer(rf"{var_pat}\s*=(?!=)", tail):
        stmt = statement_span(tail, m.end())
        expr_end = m.end() + len(stmt)
        if expr_end > 0 and tail[expr_end - 1 : expr_end] == ";":
            expr_end -= 1
        events.append((m.start(), "assign", m.end(), expr_end))
    for m in re.finditer(
        rf"{var_pat}\s*\.\s*([A-Za-z_]\w*)\s*\(", tail
    ):
        method = m.group(1)
        if method in ARGV_READS:
            continue
        open_idx = tail.find("(", m.end() - 1)
        close = matching_delim(tail, open_idx, "(", ")")
        kind = "append" if method in ARGV_APPENDS else "reset"
        events.append((m.start(), kind, open_idx + 1, close))
    for m in re.finditer(rf"&\s*mut\s*(?:\*\s*)?(?:\(\s*)?{re.escape(var)}\b\s*\)?", tail):
        events.append((m.start(), "reset", m.end(), m.end()))
    for m in re.finditer(rf"{var_pat}\s*\[", tail):
        open_idx = m.end() - 1
        close = matching_delim(tail, open_idx, "[", "]")
        rest = tail[close + 1 :]
        if re.match(r"\s*(?:\+|-|\*|/|%|\^|&|\|)?=(?!=)", rest) or re.match(
            r"\s*\.\s*[A-Za-z_]\w*\s*\(", rest
        ):
            events.append((m.start(), "reset", 0, 0))
    for _, kind, arg_start, arg_end in sorted(events):
        fragment = tail[arg_start:arg_end]
        if kind == "assign":
            has_dash, has_marker = expr_guard_flags(text, fragment)
        elif kind == "append":
            f_dash, f_marker = expr_guard_flags(text, fragment)
            has_dash = has_dash or f_dash
            has_marker = has_marker or f_marker
        elif kind == "reset":
            has_dash, has_marker = False, False
    return has_dash and has_marker


def runner_call_guarded(text: str, pos: int) -> bool:
    fn = enclosing_fn(text, pos)
    if fn is None or fn[0] in RUNNER_DEFS:
        return True
    open_idx = text.find("(", pos)
    if open_idx < 0:
        return False
    call_args = balanced_call_args(text, open_idx)
    arg = split_first_arg(call_args).strip()
    ident = re.fullmatch(r"&?\s*(?:mut\s+)?([A-Za-z_]\w*)(?:\[\.\.\])?", arg)
    if ident:
        var = ident.group(1)
        body = text[fn[2] : fn[3]]
        return argv_var_guarded(text, fn, body, var, pos)
    # Inline helper argument such as `run_ffmpeg(&frame_args(spec))`.
    return guarded_expr(text, arg)


for path in files_under("crates"):
    if is_test_path(path):
        continue
    text = production_text(path)
    rel = path.relative_to(root).as_posix()
    for m in RUNNER_CALL.finditer(text):
        if not runner_call_guarded(text, m.start()):
            line = text.count("\n", 0, m.start()) + 1
            add(
                rel,
                line,
                "run_ffmpeg caller argv must include -- and a local_path_arg/input_args path guard",
            )
            break

# Every production ffmpeg/ffprobe/mpv spawn site is scanned, including
# nonliteral programs reached through const/static/let aliases; the maps are
# ratchets of known sites, so a new or duplicate spawn fails until reviewed.
EXPECTED_SPAWNS = {
    "crates/nle-ffmpeg/src/detect.rs": 1,
    "crates/nle-ffmpeg/src/probe.rs": 4,
    "crates/nle-ffmpeg/src/sampling/ffmpeg.rs": 1,
    "crates/nle-ffmpeg/src/trim.rs": 1,
    "crates/nle-cli/src/cmd/sheet.rs": 2,
    "crates/nle-cli/src/filmstrip.rs": 1,
    "crates/nle-cli/src/preview/black.rs": 1,
    "crates/nle-cli/src/thumbnails.rs": 1,
    "crates/nle-cli/src/waveform.rs": 1,
}
EXPECTED_MPV_SPAWNS = {"crates/nle-cli/src/mpv.rs": 1}


def literal_names(rhs: str) -> str:
    return " ".join(lit.strip('"') for lit in string_literals(rhs))


def ffmpeg_tool_literal(rhs: str) -> bool:
    return bool(re.search(r"\b(?:ffmpeg|ffprobe)\b", literal_names(rhs)))


def mpv_tool_literal(rhs: str) -> bool:
    return bool(re.search(r"\bmpv\b", literal_names(rhs)))


actual_ffmpeg_spawns: dict[str, int] = {}
actual_mpv_spawns: dict[str, int] = {}
for path in files_under("crates"):
    if is_test_path(path):
        continue
    text = production_text(path)
    ffmpeg_tainted = tainted_vars(text, ffmpeg_tool_literal)
    mpv_tainted = tainted_vars(text, mpv_tool_literal)
    ffmpeg_matches: list[re.Match[str]] = []
    mpv_matches: list[re.Match[str]] = []
    for m in re.finditer(r"Command::new\s*\(", text):
        args = balanced_call_args(text, m.end() - 1)
        literals = literal_names(args)
        ffmpeg_program = bool(re.search(r"\b(?:ffmpeg|ffprobe)\b", literals)) or any(
            re.search(rf"\b{re.escape(v)}\b", args) for v in ffmpeg_tainted
        )
        mpv_program = bool(re.search(r"\bmpv\b", literals)) or any(
            re.search(rf"\b{re.escape(v)}\b", args) for v in mpv_tainted
        )
        if ffmpeg_program:
            ffmpeg_matches.append(m)
        if mpv_program:
            mpv_matches.append(m)
    if not ffmpeg_matches and not mpv_matches:
        continue
    rel = path.relative_to(root).as_posix()
    if ffmpeg_matches:
        actual_ffmpeg_spawns[rel] = len(ffmpeg_matches)
    if mpv_matches:
        actual_mpv_spawns[rel] = len(mpv_matches)
    for m in ffmpeg_matches:
        spawn_line = text.count("\n", 0, m.start()) + 1
        if not spawn_guarded(text, m.start()):
            add(
                rel,
                spawn_line,
                "ffmpeg/ffprobe spawn must place positional paths after --"
                " and route them through local_path_arg",
            )


def check_spawn_allowlist(
    kind: str,
    label: str,
    allowlist: dict[str, int],
    actual: dict[str, int],
) -> None:
    """Exact allowlist equality: stale budgets, extra sites and missing rows fail."""
    for rel in sorted(set(allowlist) | set(actual)):
        expected = allowlist.get(rel)
        found = actual.get(rel, 0)
        if expected == found:
            continue
        if expected is None:
            add(rel, 1, f"{label} is not in the checked invocation allowlist")
        elif found > expected:
            add(
                rel,
                1,
                f"unexpected {kind} spawn site(s) in {rel}"
                f" (found {found}, allowlist {expected})",
            )
        else:
            add(
                rel,
                1,
                f"stale {kind} spawn allowlist entry for {rel}"
                f" (expected {expected}, found {found})",
            )


check_spawn_allowlist(
    "ffmpeg/ffprobe", "new production ffmpeg/ffprobe spawn site", EXPECTED_SPAWNS, actual_ffmpeg_spawns
)
check_spawn_allowlist("mpv", "mpv spawn site", EXPECTED_MPV_SPAWNS, actual_mpv_spawns)

mpv = root / "crates/nle-cli/src/mpv.rs"
if not mpv.is_file():
    add("crates/nle-cli/src/mpv.rs", 1, "mpv wrapper is missing")
else:
    text = production_text(mpv)
    spawn_args = find_fn_body(text, "spawn_args")
    if spawn_args is None:
        add("crates/nle-cli/src/mpv.rs", 1, "mpv wrapper must have a production spawn_args builder")
    else:
        if '"--no-config"' not in spawn_args:
            add("crates/nle-cli/src/mpv.rs", 1, "mpv spawn_args must include --no-config")
        if '"--input-ipc-server=' not in spawn_args:
            add(
                "crates/nle-cli/src/mpv.rs",
                1,
                "mpv spawn_args must include an isolated --input-ipc-server socket",
            )
    if 'Command::new("mpv")' not in text:
        add("crates/nle-cli/src/mpv.rs", 1, "mpv wrapper must keep the Command::new(\"mpv\") spawn")

# 5. Standards follow-ups: network, cargo ownership, sampling purity, quiet
# monitor renders, Rex pane lifecycle/order and protocol timeout ownership.
for path in files_under("crates"):
    if is_test_path(path):
        continue
    text = production_text(path)
    rel = path.relative_to(root).as_posix()
    for m in re.finditer(r"\b(?:TcpListener|TcpStream|UdpSocket)\b", text):
        line = text.count("\n", 0, m.start()) + 1
        if rel != "crates/nle-cli/src/preview/stream.rs" or m.group(0) != "TcpListener":
            add(rel, line, "external network is only allowed through the loopback preview stream")
    if rel == "crates/nle-cli/src/preview/stream.rs":
        if '"127.0.0.1' not in text:
            add(rel, 1, "the preview stream must bind loopback 127.0.0.1")
        if "0.0.0.0" in text:
            add(rel, 1, "the preview stream must never bind 0.0.0.0")
    if "--vo-kitty-use-shm" in text:
        line = text.count("\n", 0, text.index("--vo-kitty-use-shm")) + 1
        add(rel, line, "the Rex pane must never pass --vo-kitty-use-shm")

for path in sorted((root / "crates" / "nle-ffmpeg" / "src" / "sampling").rglob("*.rs")):
    if is_test_path(path):
        continue
    text = production_text(path)
    rel = path.relative_to(root).as_posix()
    if re.search(
        r"nile\.json|\.[\"']?nile|\b(?:Project|Document|timeline|Clip|Track|Segment)\b",
        text,
    ):
        add(rel, 1, "sampling must stay free of .nile paths, timelines and project state")

def cargo_config_source_overrides(value, path: tuple[str, ...] = ()) -> list[str]:
    found: list[str] = []
    if isinstance(value, dict):
        for key, child in value.items():
            child_path = path + (str(key),)
            if key in {"source", "replace-with", "git"}:
                found.append(".".join(child_path))
            found.extend(cargo_config_source_overrides(child, child_path))
    elif isinstance(value, list):
        for child in value:
            found.extend(cargo_config_source_overrides(child, path))
    return found


def check_cargo_config_sources(config_path: Path, rel: str) -> None:
    if not config_path.is_file():
        return
    try:
        config_data = tomllib.loads(config_path.read_text())
    except tomllib.TOMLDecodeError as exc:
        add(rel, 1, f"invalid TOML: {exc}")
        return
    overrides = cargo_config_source_overrides(config_data)
    if overrides:
        add(
            rel,
            1,
            "cargo config must not define [source.*], replace-with or git"
            f" source overrides ({', '.join(overrides)})",
        )


cargo_config = root / ".cargo" / "config.toml"
if not cargo_config.is_file():
    add(".cargo/config.toml", 1, "cargo config must own the target/lld flags")
else:
    try:
        config = tomllib.loads(cargo_config.read_text())
    except tomllib.TOMLDecodeError as exc:
        add(".cargo/config.toml", 1, f"invalid TOML: {exc}")
    else:
        overrides = cargo_config_source_overrides(config)
        if overrides:
            add(
                ".cargo/config.toml",
                1,
                "cargo config must not define [source.*], replace-with or git"
                f" source overrides ({', '.join(overrides)})",
            )
        targets = config.get("target", {})
        linux_targets = {
            name: table
            for name, table in targets.items()
            if isinstance(table, dict) and "linux" in name
        } if isinstance(targets, dict) else {}
        if not linux_targets:
            add(".cargo/config.toml", 1, "cargo config must declare Linux lld targets")
        for name, table in linux_targets.items():
            flags = table.get("rustflags", [])
            if not isinstance(flags, list) or not any(
                "-fuse-ld=lld" in str(flag) for flag in flags
            ):
                add(
                    ".cargo/config.toml",
                    1,
                    f"target {name} must keep the lld link flag",
                )
check_cargo_config_sources(root / ".cargo" / "config", ".cargo/config")
lock = root / "Cargo.lock"
if not lock.is_file():
    add("Cargo.lock", 1, "Cargo.lock must be committed")
elif (root / ".git").exists() and shutil.which("git"):
    tracked = subprocess.run(
        ["git", "-C", str(root), "ls-files", "--error-unmatch", "Cargo.lock"],
        capture_output=True,
    )
    if tracked.returncode != 0:
        add("Cargo.lock", 1, "Cargo.lock must be committed (tracked by git)")
cargo_toml = root / "Cargo.toml"
if cargo_toml.is_file():
    cargo_text = cargo_toml.read_text()
    for profile in ("[profile.release]", "[profile.dev]"):
        if profile not in cargo_text:
            add("Cargo.toml", 1, f"Cargo.toml must own {profile}")
for path in sorted((root / "scripts").glob("*.sh")):
    if path.name == "standards-boundaries.sh":
        continue
    rel = path.relative_to(root).as_posix()
    for m in re.finditer(
        r"(?m)^\s*(?:export\s+)?(?:RUSTFLAGS|RUSTC(?:_WRAPPER)?|CARGO_PROFILE_[A-Z_]+|CARGO_TARGET_[A-Z0-9_]+_LINKER)\s*=",
        path.read_text(),
    ):
        line = path.read_text().count("\n", 0, m.start()) + 1
        add(rel, line, "cargo flags/profile/lld belong in Cargo.toml/.cargo/config.toml")

QUIET_RENDERS = [
    ("crates/nle-cli/src/proxy/render.rs", "export_quiet_progress(",
     "the monitor proxy render must stay quiet"),
    ("crates/nle-cli/src/preview/still.rs", "still_quiet(",
     "the monitor still must stay on the quiet preview graph"),
    ("crates/nle-cli/src/preview/stream.rs", "export_quiet_progress_cancel(",
     "the loopback stream must stay quiet"),
    ("crates/nle-cli/src/cmd/still.rs", "still_export_quiet(",
     "nile still must use the export graph"),
]
for rel, token, why in QUIET_RENDERS:
    path = root / rel
    if not path.is_file():
        add(rel, 1, "expected monitor render file is missing")
        continue
    text = production_text(path)
    if token not in text:
        add(rel, 1, why)
    if rel == "crates/nle-cli/src/proxy/render.rs" and re.search(r"\bexport\s*\(", text):
        add(rel, 1, "the monitor proxy render must not call the echoing export")

jobs_rel = "crates/nle-cli/src/tui/jobs.rs"
jobs = root / jobs_rel
if not jobs.is_file():
    add(jobs_rel, 1, "preview jobs file is missing")
else:
    jobs_text = production_text(jobs)
    if not re.search(
        r"std::thread::spawn\s*\(\s*move\s*\|\|\s*\{[^}]*ensure_black_file\s*\(",
        jobs_text,
        re.S,
    ):
        add(jobs_rel, 1, "the black filler must be warmed off-thread")
    import_body = find_fn_body(jobs_text, "start_import")
    if import_body is None:
        add(jobs_rel, 1, "import expansion and probing must run on a worker")
    else:
        closures = []
        for m in re.finditer(r"std::thread::spawn\s*\(\s*move\s*\|\|\s*\{", import_body):
            open_idx = m.end() - 1
            end = matching_delim(import_body, open_idx, "{", "}")
            closures.append((m.start(), end + 1, import_body[open_idx + 1 : end]))
        probes = [m.start() for m in re.finditer(r"nle_ffmpeg::probe\s*\(", import_body)]
        if not closures or not probes or any(
            not any(start <= pos < end for start, end, _ in closures)
            for pos in probes
        ):
            add(jobs_rel, 1, "import expansion and probing must run inside a worker closure")

launcher_rel = "crates/nle-cli/src/cmd/project/launcher.rs"
launcher = root / launcher_rel
if not launcher.is_file():
    add(launcher_rel, 1, "TUI launcher is missing")
else:
    text = production_text(launcher)
    lock_at = text.find("lock_live_tui")
    spawn_at = text.find("MpvPlayer::spawn")
    if lock_at < 0 or spawn_at < 0:
        add(launcher_rel, 1, "launcher must take the session lock and spawn the monitor")
    elif spawn_at < lock_at:
        add(launcher_rel, 1, "the session lock must be taken before the monitor pane is split")
    if not re.search(r"tui::run\([^;]*!no_stream", text):
        add(launcher_rel, 1, "the launcher must pass !no_stream to the TUI")

for path in sorted((root / "crates" / "nle-protocol" / "src").rglob("*.rs")):
    if is_test_path(path):
        continue
    text = production_text(path)
    if "set_read_timeout" in text:
        rel = path.relative_to(root).as_posix()
        add(rel, 1, "timeouts belong to the transport owner, not nle-protocol")

transport_rel = "crates/nle-cli/src/serve/transport.rs"
transport = root / transport_rel
if not transport.is_file():
    add(transport_rel, 1, "serve transport is missing")
else:
    text = production_text(transport)
    if "set_read_timeout" not in text or not re.search(r"thread::(?:spawn|Builder)", text):
        add(transport_rel, 1, "serve transport must own socket timeouts and the stdio pump")

mcp_main_rel = "crates/nile-mcp/src/main.rs"
mcp_main = root / mcp_main_rel
if not mcp_main.is_file():
    add(mcp_main_rel, 1, "nile-mcp socket client is missing")
elif "set_read_timeout" not in production_text(mcp_main):
    add(
        mcp_main_rel,
        1,
        "nile-mcp socket client must bound reads with set_read_timeout",
    )

rex_rel = "crates/nle-cli/src/rex.rs"
rex = root / rex_rel
if not rex.is_file():
    add(rex_rel, 1, "rex pane launcher is missing")
else:
    rex_text = production_text(rex)
    const_ok = re.search(
        r"const\s+SPLIT_TIMEOUT\s*:\s*Duration\s*=\s*Duration::from_secs\(10\)\s*;",
        rex_text,
    )
    split_body = find_fn_body(rex_text, "split_with")
    if (
        not const_ok
        or split_body is None
        or "split_with_timeout" not in split_body
        or "SPLIT_TIMEOUT" not in split_body
    ):
        add(rex_rel, 1, "the Rex split timeout must stay 10 s and be used by split_with")

mpv_rel = "crates/nle-cli/src/mpv.rs"
if not mpv.is_file():
    add(mpv_rel, 1, "mpv wrapper is missing")
else:
    mpv_text = production_text(mpv)
    drop_body = find_fn_body(mpv_text, "drop")
    if drop_body is None or "rex::close" not in drop_body:
        add(mpv_rel, 1, "normal monitor exit must close its Rex pane")
    cleanup = find_fn_body(mpv_text, "cleanup_failed")
    if cleanup is None:
        add(mpv_rel, 1, "failed pane cleanup_failed is missing")
    else:
        tail_at = cleanup.find("rex::screen_tail")
        fallback_at = cleanup.find("or_else")
        close_at = cleanup.find("rex::close")
        kill_at = cleanup.find("pane.client.kill()")
        if not all(i >= 0 for i in (tail_at, fallback_at, close_at, kill_at)):
            add(mpv_rel, 1, "a failed pane launch must inspect the pane, close it and kill the client")
        elif not (tail_at < fallback_at < close_at < kill_at):
            add(mpv_rel, 1, "failed pane cleanup must read the tail/fallback, close and kill the client")

for rel in [
    "crates/nle-ffmpeg/src/probe.rs",
    "crates/nle-ffmpeg/src/sampling/ffmpeg.rs",
    "crates/nle-cli/src/waveform.rs",
    "crates/nle-cli/src/thumbnails.rs",
    "crates/nle-cli/src/filmstrip.rs",
    "crates/nle-cli/src/cmd/sheet.rs",
    "crates/nle-cli/src/preview/black.rs",
]:
    path = root / rel
    if not path.is_file() or not re.search(r"local_path_arg_os\s*\(", production_text(path)):
        add(rel, 1, "OsString ffmpeg argv must call local_path_arg_os for paths")

for path in files_under("crates"):
    if is_test_path(path):
        continue
    text = production_text(path)
    if re.search(r"\.arg\s*\(\s*(?:&\s*)?(?:[A-Za-z_]\w*::)*local_path_arg\s*\(", text):
        add(
            path.relative_to(root).as_posix(),
            1,
            "Command::arg needs OsString paths; use local_path_arg_os",
        )

if errors:
    for err in errors:
        print(f"standards-boundaries: {err}", file=sys.stderr)
    print(f"standards-boundaries: {len(errors)} violation(s)", file=sys.stderr)
    sys.exit(1)
print("standards-boundaries: ok (crate purity, expert boundaries, dependency allowlist, argv/mpv and follow-up guards)")
PY
