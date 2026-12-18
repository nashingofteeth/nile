#!/usr/bin/env bash
# Ratchet the line counts of agent/user-facing Markdown docs.
#
# Usage: scripts/doc-budget.sh [--update|--self-test]
#
# Scope: README.md, PLAN.md and docs/**/*.md (tickets excluded; AGENTS.md keeps
# its raw-line ceiling in scripts/line-budget.txt). Every scoped file has a
# ceiling in scripts/doc-budget.txt; a file may only shrink unless --update
# lowers it. --update appends new files at their current count and refuses to
# raise a ceiling.
set -euo pipefail
set -f

self_dir=$(cd "$(dirname "$0")" && pwd -P)
root=$(cd "${DOC_BUDGET_ROOT:-$self_dir/..}" && pwd -P)
cd "$root"
list=scripts/doc-budget.txt

count_lines() { awk 'END { print NR + 0 }' "$1"; }

doc_files() {
  {
    for f in README.md PLAN.md; do
      [ -f "$f" ] && printf '%s\n' "$f"
    done
    if [ -d docs ]; then
      find docs -type f -name '*.md' | LC_ALL=C sort
    fi
  } | awk '!seen[$0]++'
}

mode=check
case "${1:-}" in
  "") ;;
  --update) mode=update ;;
  --self-test) mode=selftest ;;
  *) echo "usage: scripts/doc-budget.sh [--update|--self-test]" >&2; exit 2 ;;
esac

if [ "$mode" = selftest ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/scripts" "$tmp/docs/pitfalls"
  cp "$0" "$tmp/scripts/doc-budget.sh"
  : > "$tmp/scripts/doc-budget.txt"
  printf '# one\ntwo\n' > "$tmp/README.md"
  printf '# doc\nline\nline\n' > "$tmp/docs/pitfalls/example.md"
  run() { (cd "$tmp" && DOC_BUDGET_ROOT="$tmp" bash scripts/doc-budget.sh "$@"); }
  run --update >/dev/null || {
    echo "doc-budget: self-test: update failed" >&2
    exit 1
  }
  run >/dev/null || {
    echo "doc-budget: self-test: baseline did not pass" >&2
    exit 1
  }
  printf 'extra\n' >> "$tmp/docs/pitfalls/example.md"
  if run 2>/dev/null; then
    echo "doc-budget: self-test: growth passed" >&2
    exit 1
  fi
  printf '# doc\nline\nline\n' > "$tmp/docs/pitfalls/example.md"
  printf '# one\n' > "$tmp/README.md"
  run --update >/dev/null || {
    echo "doc-budget: self-test: shrink update failed" >&2
    exit 1
  }
  grep -qx 'README.md 1' "$tmp/scripts/doc-budget.txt" || {
    echo "doc-budget: self-test: shrink was not lowered" >&2
    exit 1
  }
  printf '# new\n' > "$tmp/PLAN.md"
  if run 2>/dev/null; then
    echo "doc-budget: self-test: unbudgeted doc passed" >&2
    exit 1
  fi
  run --update >/dev/null || {
    echo "doc-budget: self-test: new doc update failed" >&2
    exit 1
  }
  run >/dev/null || {
    echo "doc-budget: self-test: new baseline failed" >&2
    exit 1
  }
  printf 'extra\n' >> "$tmp/README.md"
  if run --update 2>/dev/null; then
    echo "doc-budget: self-test: update raised a ceiling" >&2
    exit 1
  fi
  echo "doc-budget: self-test ok"
  exit 0
fi

[ -f "$list" ] || {
  echo "doc-budget: missing $list" >&2
  exit 1
}

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
actual="$work/actual"
limit="$work/limit"
next="$work/next"
doc_files > "$actual"
awk '!/^[[:space:]]*#/ && NF != 0 { print $1, $2 }' "$list" > "$limit"

if [ "$mode" = check ]; then
  bad=0
  while IFS= read -r file; do
    [ -f "$file" ] || continue
    if ! awk -v f="$file" '$1 == f { found = 1 } END { exit !found }' "$limit"; then
      echo "doc-budget: unbudgeted doc: $file ($(count_lines "$file") lines); add a ceiling to scripts/doc-budget.txt" >&2
      bad=1
    fi
  done < "$actual"
  while read -r file max; do
    if [ ! -f "$file" ]; then
      echo "doc-budget: $file is gone (run scripts/doc-budget.sh --update)" >&2
      bad=1
      continue
    fi
    case "$max" in
      '' | *[!0-9]*)
        echo "doc-budget: bad entry: $file $max" >&2
        bad=1
        continue
        ;;
    esac
    nlines=$(count_lines "$file")
    if [ "$nlines" -gt "$max" ]; then
      echo "doc-budget: $file grew $max -> $nlines (over budget)" >&2
      bad=1
    fi
  done < "$limit"
  [ "$bad" = 0 ] || exit 1
  total=0
  while read -r file max; do
    [ -f "$file" ] && total=$((total + $(count_lines "$file")))
  done < "$limit"
  echo "doc-budget: ok ($(wc -l < "$actual" | tr -d ' ') docs, $total lines)"
  exit 0
fi

# update: keep comments/order, lower ceilings, append new files, never raise.
bad=0
: > "$next"
while IFS= read -r line; do
  case "$line" in
    '' | '#'*) printf '%s\n' "$line" >> "$next"; continue ;;
  esac
  file=${line%% *}
  max=${line##* }
  if [ ! -f "$file" ]; then
    echo "doc-budget: dropped $file (file is gone)"
    continue
  fi
  case "$max" in '' | *[!0-9]*) echo "doc-budget: bad entry: $line" >&2; bad=1; printf '%s\n' "$line" >> "$next"; continue ;; esac
  nlines=$(count_lines "$file")
  if [ "$nlines" -gt "$max" ]; then
    echo "doc-budget: $file grew $max -> $nlines (over budget)" >&2
    bad=1
    printf '%s %s\n' "$file" "$max" >> "$next"
  else
    if [ "$nlines" -lt "$max" ]; then
      echo "doc-budget: $file $max -> $nlines"
    fi
    printf '%s %s\n' "$file" "$nlines" >> "$next"
  fi
done < "$list"
while IFS= read -r file; do
  [ -f "$file" ] || continue
  if ! awk -v f="$file" '$1 == f { found = 1 } END { exit !found }' "$limit"; then
    nlines=$(count_lines "$file")
    printf '%s %s\n' "$file" "$nlines" >> "$next"
    echo "doc-budget: added $file $nlines"
  fi
done < "$actual"
if [ "$bad" != 0 ]; then
  echo "doc-budget: update refused (a listed doc grew)" >&2
  exit 1
fi
mv "$next" "$list"
echo "doc-budget: updated $list"
