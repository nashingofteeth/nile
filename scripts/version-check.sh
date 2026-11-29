#!/usr/bin/env bash
# Keep the version prose in step with the constants.
#
# Usage: scripts/version-check.sh
#
# The comment lists beside PROJECT_VERSION and HISTORY_VERSION are the
# canonical histories; PLAN.md and docs/pitfalls/sequences.md repeat the
# current number in fixed phrases. A bump that edits only some of them used to
# be invisible until a reader noticed; this makes it a gate failure.
set -euo pipefail
cd "$(dirname "$0")/.."

project=$(sed -n 's/^pub const PROJECT_VERSION: u32 = \([0-9][0-9]*\);$/\1/p' \
  crates/nle-core/src/project/mod.rs)
history=$(sed -n 's/^pub const HISTORY_VERSION: u32 = \([0-9][0-9]*\);$/\1/p' \
  crates/nle-core/src/edit/mod.rs)
if [ -z "$project" ] || [ -z "$history" ]; then
  echo "version-check: cannot read PROJECT_VERSION/HISTORY_VERSION" >&2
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

# The last `/// vN` line before each constant is its history's newest entry.
comment_version() { # const-name file
  awk -v name="$1" \
    '$0 ~ "^pub const " name ":" {exit} /^\/\/\/ .*v[0-9][0-9]*/ {last=$0}
     END {print last}' "$2" |
    grep -o 'v[0-9][0-9]*' | tail -1 | tr -d v || true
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

phrase PLAN.md "(v$project, or"
phrase PLAN.md "sidecar v$history ("
phrase PLAN.md "Project v$project/history v$history"
phrase docs/pitfalls/sequences.md "Project files are v$project"
phrase docs/pitfalls/sequences.md "History sidecars are v$history"

if [ "$fail" -ne 0 ]; then
  echo "version-check: bump every list together" >&2
  exit 1
fi
echo "version-check: ok (project v$project, history v$history)"
