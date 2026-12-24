#!/usr/bin/env bash
# Install `nile`, the protocol-backed `nile-mcp` bridge and the `nle` alias.
set -euo pipefail
cd "$(dirname "$0")/.."

cargo install --locked --force --path crates/nle-cli
cargo install --locked --force --path crates/nile-mcp
bin_dir="${CARGO_HOME:-$HOME/.cargo}/bin"
ln -sf "$bin_dir/nile" "$bin_dir/nle"
