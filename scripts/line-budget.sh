#!/usr/bin/env bash
# Fail when a Rust source file outgrows its line budget.
#
# New Rust files are capped at 800 code lines (blank and `//`-comment lines
# excluded; tests included), so documentation can grow without failing the
# budget. Files already over the cap are grandfathered in
# scripts/line-budget.txt with their current count and may only shrink.
# `AGENTS.md` is ratcheted by total lines (target 250).
# After a split or prune, `--update` lowers or removes entries, preserving the
# file's comments and order, and refuses to add or raise one.
set -euo pipefail
cd "$(dirname "$0")/.."

cap=800
list=scripts/line-budget.txt
update=0
case "${1:-}" in
  "") ;;
  --update) update=1 ;;
  *) echo "usage: scripts/line-budget.sh [--update]" >&2; exit 2 ;;
esac

[ -f "$list" ] || {
  echo "line-budget: missing $list" >&2
  exit 1
}

tracked=$(mktemp)
counts=$(mktemp)
next=$(mktemp)
listed=$(mktemp)
trap 'rm -f "$tracked" "$counts" "$next" "$listed"' EXIT

count_lines() {
  if [ "$1" = "AGENTS.md" ]; then
    wc -l < "$1"
  else
    awk '!/^[[:space:]]*$/ && !/^[[:space:]]*\/\// { n++ } END { print n + 0 }' "$1"
  fi
}

git ls-files '*.rs' 'AGENTS.md' > "$tracked"
while IFS= read -r file; do
  printf '%s %s\n' "$(count_lines "$file")" "$file" >> "$counts"
done < "$tracked"

lines_of() {
  awk -v p="$1" '$2 == p { print $1; exit }' "$counts"
}

if [ "$update" = 0 ]; then
  if ! awk -v cap="$cap" '
    function report(message) {
      print message > "/dev/stderr"
      bad = 1
    }
    NR == FNR {
      if ($0 ~ /^[[:space:]]*#/ || NF != 2) next
      if ($2 !~ /^[0-9]+$/) {
        report("line-budget: bad entry: " $0)
        next
      }
      limit[$1] = $2
      next
    }
    {
      lines = $1
      file = $2
      seen[file] = 1
      if (file in limit) {
        max = limit[file]
        if (lines > max) {
          report("line-budget: " file " grew " max " -> " lines " (over budget)")
        }
      } else if (lines > cap) {
        report("line-budget: new file " file " has " lines " lines (cap " cap ")")
      }
    }
    END {
      for (file in limit) {
        if (!(file in seen)) {
          report("line-budget: " file " is gone (run --update)")
        }
      }
      exit bad ? 1 : 0
    }
  ' "$list" "$counts"; then
    exit 1
  fi
  echo "line-budget: ok"
  exit 0
fi

bad=0
while IFS= read -r line; do
  case "$line" in
    "" | "#"*) printf '%s\n' "$line" >> "$next"; continue ;;
  esac
  path=${line%% *}
  max=${line##* }
  case "$max" in
    "" | *[!0-9]*)
      echo "line-budget: bad entry: $line" >&2
      bad=1
      printf '%s\n' "$line" >> "$next"
      continue
      ;;
  esac
  if ! grep -Fxq "$path" "$tracked"; then
    echo "line-budget: dropped $path (file is gone)" >&2
    continue
  fi
  lines=$(lines_of "$path")
  if [ "$lines" -gt "$max" ]; then
    echo "line-budget: $path grew $max -> $lines (over budget)" >&2
    bad=1
    printf '%s %s\n' "$path" "$max" >> "$next"
    printf '%s\n' "$path" >> "$listed"
    continue
  fi
  # `.rs` entries drop out once they reach the cap; AGENTS.md has its own
  # budget (target 250), so it stays listed and only shrinks.
  if [ "$path" = "AGENTS.md" ] || [ "$lines" -gt "$cap" ]; then
    printf '%s %s\n' "$path" "$lines" >> "$next"
    printf '%s\n' "$path" >> "$listed"
    if [ "$lines" -lt "$max" ]; then
      echo "line-budget: $path $max -> $lines" >&2
    fi
  else
    echo "line-budget: dropped $path ($lines <= $cap)" >&2
  fi
done < "$list"

# A newly tracked file over the cap can never be added by --update.
while IFS= read -r file; do
  if ! grep -Fxq "$file" "$listed" && ! grep -Fq "$file " "$list"; then
    lines=$(lines_of "$file")
    if [ "$lines" -gt "$cap" ]; then
      echo "line-budget: new file $file has $lines lines (cap $cap)" >&2
      bad=1
    fi
  fi
done < "$tracked"

if ! grep -Fxq "AGENTS.md" "$listed"; then
  echo "line-budget: AGENTS.md must keep a budget entry" >&2
  bad=1
fi

if [ "$bad" = 0 ]; then
  mv "$next" "$list"
  echo "line-budget: updated $list"
  exit 0
fi
exit 1
