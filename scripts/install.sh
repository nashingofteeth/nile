#!/usr/bin/env bash
# Install `nile`, the protocol-backed `nile-mcp` bridge and the `nle` alias.
#
# Usage: scripts/install.sh [--skill]
#   --skill  also install the bundled agent skill into the OpenCode global
#            skill dir (automatic when the OpenCode config dir exists)
set -euo pipefail
cd "$(dirname "$0")/.."

skill=0
case "${1:-}" in
  --skill) skill=1 ;;
  "") ;;
  *)
    echo "usage: scripts/install.sh [--skill]" >&2
    exit 2
    ;;
esac

cargo install --locked --force --path crates/nle-cli
cargo install --locked --force --path crates/nile-mcp
bin_dir="${CARGO_HOME:-$HOME/.cargo}/bin"
ln -sf "$bin_dir/nile" "$bin_dir/nle"
config_dir="${XDG_CONFIG_HOME:-$HOME/.config}"
# Ignore a relative XDG_CONFIG_HOME (invalid per the XDG spec), matching nile.
if [ -n "${XDG_CONFIG_HOME:-}" ] && [[ "$XDG_CONFIG_HOME" != /* ]]; then
  config_dir="$HOME/.config"
fi
if [ "$skill" = 1 ] || [ -d "$config_dir/opencode" ]; then
  "$bin_dir/nile" skill install
fi
