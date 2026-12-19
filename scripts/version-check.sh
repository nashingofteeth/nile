#!/usr/bin/env bash
# Keep the version prose in step with the constants.
#
# Usage: scripts/version-check.sh [--self-test]
#
# The comment lists beside PROJECT_VERSION and HISTORY_VERSION are the
# canonical histories; PLAN.md and docs/pitfalls/sequences.md repeat the
# current number in fixed phrases. A bump that edits only some of them used to
# be invisible until a reader noticed; this makes it a gate failure.
set -euo pipefail

script_dir=$(cd "$(dirname "$0")" && pwd)
script=$script_dir/$(basename "$0")
root=${NILE_VERSION_CHECK_ROOT:-"$script_dir/.."}
cd "$root"

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/crates/nle-core/src/project" "$tmp/crates/nle-core/src/edit" \
    "$tmp/crates/nle-core/src/analysis" "$tmp/crates/nle-core/src/jobs" \
    "$tmp/crates/nle-protocol/src/call" "$tmp/crates/nle-cli/src/analysis" \
    "$tmp/docs/pitfalls"
  cp crates/nle-core/src/project/mod.rs "$tmp/crates/nle-core/src/project/"
  cp crates/nle-core/src/edit/mod.rs "$tmp/crates/nle-core/src/edit/"
  cp crates/nle-core/src/analysis/product.rs "$tmp/crates/nle-core/src/analysis/"
  cp crates/nle-core/src/jobs/mod.rs "$tmp/crates/nle-core/src/jobs/"
  cp crates/nle-core/src/report.rs "$tmp/crates/nle-core/src/"
  cp crates/nle-protocol/src/call/mod.rs "$tmp/crates/nle-protocol/src/call/"
  cp crates/nle-cli/src/analysis/mod.rs "$tmp/crates/nle-cli/src/analysis/"
  cp PLAN.md "$tmp/PLAN.md"
  cp AGENTS.md "$tmp/AGENTS.md"
  cp docs/standards.toml "$tmp/docs/standards.toml"
  cp docs/clipgen-port.md "$tmp/docs/clipgen-port.md"
  cp docs/pitfalls/sequences.md "$tmp/docs/pitfalls/sequences.md"
  cp docs/history.md "$tmp/docs/history.md"

  run() { NILE_VERSION_CHECK_ROOT="$tmp" "$script" >/dev/null; }

  run || {
    echo "version-check: self-test: the current tree failed" >&2
    exit 1
  }
  # An older number mentioned after the newest one must not become "the"
  # version; the max over the comment block wins. (No `sed -i`: BSD sed
  # needs an argument macOS would not pass.)
  awk '!done && /^pub const PROJECT_VERSION/ {
         print "/// v20 came before this line"; done = 1
       }
       {print}' "$tmp/crates/nle-core/src/project/mod.rs" \
    > "$tmp/crates/nle-core/src/project/mod.rs.new"
  mv "$tmp/crates/nle-core/src/project/mod.rs.new" \
    "$tmp/crates/nle-core/src/project/mod.rs"
  run || {
    echo "version-check: self-test: an older mention broke the max" >&2
    exit 1
  }
  # The handoff table is guarded row by row. Mutate it while PLAN is still
  # pristine, or the stale-headline test below would mask a missing guard.
  cp "$tmp/docs/clipgen-port.md" "$tmp/docs/clipgen-port.md.keep"
  awk '{ if ($0 ~ /project \| \*\*/) sub(/\*\*[0-9]+\*\*/, "**0**"); print }' \
    "$tmp/docs/clipgen-port.md" > "$tmp/docs/clipgen-port.md.new"
  mv "$tmp/docs/clipgen-port.md.new" "$tmp/docs/clipgen-port.md"
  if run 2>/dev/null; then
    echo "version-check: self-test: a stale handoff row passed" >&2
    exit 1
  fi
  mv "$tmp/docs/clipgen-port.md.keep" "$tmp/docs/clipgen-port.md"
  # Each mutation is restored before the next so one stale phrase cannot mask
  # another guard's self-test.
  cp "$tmp/PLAN.md" "$tmp/PLAN.md.keep"
  sed 's/project v[0-9][0-9]*/project v0/' "$tmp/PLAN.md" > "$tmp/PLAN.md.new"
  mv "$tmp/PLAN.md.new" "$tmp/PLAN.md"
  if run 2>/dev/null; then
    echo "version-check: self-test: a stale headline passed" >&2
    exit 1
  fi
  mv "$tmp/PLAN.md.keep" "$tmp/PLAN.md"
  cp "$tmp/AGENTS.md" "$tmp/AGENTS.md.keep"
  sed 's/v[0-9][0-9]* and history v[0-9][0-9]* reject old files/v0 and history v0 reject old files/' \
    "$tmp/AGENTS.md" > "$tmp/AGENTS.md.new"
  mv "$tmp/AGENTS.md.new" "$tmp/AGENTS.md"
  if run 2>/dev/null; then
    echo "version-check: self-test: a stale AGENTS compatibility line passed" >&2
    exit 1
  fi
  mv "$tmp/AGENTS.md.keep" "$tmp/AGENTS.md"
  sed 's/current project v[0-9][0-9]*/current project v0/' \
    "$tmp/docs/standards.toml" > "$tmp/docs/standards.toml.new"
  mv "$tmp/docs/standards.toml.new" "$tmp/docs/standards.toml"
  if run 2>/dev/null; then
    echo "version-check: self-test: a stale registry rule passed" >&2
    exit 1
  fi
  echo "version-check: self-test ok"
  exit 0
fi

project=$(sed -n 's/^pub const PROJECT_VERSION: u32 = \([0-9][0-9]*\);$/\1/p' \
  crates/nle-core/src/project/mod.rs)
history=$(sed -n 's/^pub const HISTORY_VERSION: u32 = \([0-9][0-9]*\);$/\1/p' \
  crates/nle-core/src/edit/mod.rs)

# The contract versions live in several crates; read them instead of pinning
# literals, or a real bump leaves the handoff stale while this gate passes.
const_value() { # file name
  awk -v name="$2" '
    $0 ~ "^(pub )?const " name ": u32 = [0-9]+;$" {
      sub(/^.*= /, ""); sub(/;.*/, ""); print; exit
    }' "$1"
}
protocol=$(const_value crates/nle-protocol/src/call/mod.rs PROTOCOL_VERSION)
sidecar=$(const_value crates/nle-cli/src/analysis/mod.rs PROTOCOL)
sample=$(const_value crates/nle-core/src/analysis/product.rs SAMPLE_VERSION)
product=$(const_value crates/nle-core/src/analysis/product.rs PRODUCT_VERSION)
job=$(const_value crates/nle-core/src/jobs/mod.rs JOB_VERSION)
report=$(const_value crates/nle-core/src/report.rs REPORT_VERSION)
if [ -z "$project" ] || [ -z "$history" ] || [ -z "$protocol" ] \
  || [ -z "$sidecar" ] || [ -z "$sample" ] || [ -z "$product" ] \
  || [ -z "$job" ] || [ -z "$report" ]; then
  echo "version-check: cannot read the project/history/protocol/report versions" >&2
  exit 1
fi

fail=0
phrase() { # file fixed-phrase
  local file=$1 expected=$2
  if ! grep -Fq "$expected" "$file"; then
    printf 'version-check: %s is missing "%s"\n' "$file" "$expected" >&2
    fail=1
  fi
}

# The newest version in the comment block before the constant is the maximum,
# not the last token on the last line (a newest line can mention an older
# release after the new number).
comment_version() { # const-name file
  awk -v name="$1" \
    '$0 ~ "^pub const " name ":" {exit}
     /^\/\/\/ .*v[0-9][0-9]*/ {print}' "$2" |
    grep -o 'v[0-9][0-9]*' | tr -d v | sort -n | tail -1 || true
}
project_comment=$(comment_version PROJECT_VERSION crates/nle-core/src/project/mod.rs)
history_comment=$(comment_version HISTORY_VERSION crates/nle-core/src/edit/mod.rs)
if [ "$project_comment" != "$project" ]; then
  printf 'version-check: PROJECT_VERSION is v%s but its comment ends at v%s\n' \
    "$project" "${project_comment:-?}" >&2
  fail=1
fi
if [ "$history_comment" != "$history" ]; then
  printf 'version-check: HISTORY_VERSION is v%s but its comment ends at v%s\n' \
    "$history" "${history_comment:-?}" >&2
  fail=1
fi

phrase AGENTS.md "v$project and history v$history reject old files"
phrase docs/standards.toml "project v$project / history v$history"
phrase docs/standards.toml "History sidecars are v$history"
phrase docs/history.md "project v$project / history v$history"
phrase PLAN.md "(v$project, or"
phrase PLAN.md "sidecar v$history ("
phrase PLAN.md "Project v$project/history v$history"
phrase PLAN.md "project v$project /"
phrase PLAN.md "history v$history)"
phrase docs/pitfalls/sequences.md "Project files are v$project"
phrase docs/pitfalls/sequences.md "History sidecars are v$history"
phrase docs/clipgen-port.md "project | **$project** |"
phrase docs/clipgen-port.md "Undo sidecar | **$history** |"
phrase docs/clipgen-port.md "protocol (\`nle-protocol\`) | **$protocol** |"
phrase docs/clipgen-port.md "Analysis sidecar (NDJSON, host↔analyzer) | **$sidecar** |"
phrase docs/clipgen-port.md "Packed sample format | **$sample** |"
phrase docs/clipgen-port.md "Analyzer product (\`a1-…\`) | **$product** |"
phrase docs/clipgen-port.md "Job record | **$job** |"
phrase docs/clipgen-port.md "Render report | **$report** |"

if [ "$fail" -ne 0 ]; then
  echo "version-check: bump every list together" >&2
  exit 1
fi
echo "version-check: ok (project v$project, history v$history)"
