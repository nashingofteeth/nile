#!/usr/bin/env bash
# Fail when a Rust source file outgrows its line budget.
#
# New files are capped at 800 lines (tests included). Files already over the
# cap are grandfathered in scripts/line-budget.txt with their current count;
# they may only shrink. `AGENTS.md` is ratcheted the same way (target 250).
# After a split or prune, `--update` lowers or removes entries, and refuses to
# add or raise one.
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

counts=$(mktemp)
next=$(mktemp)
trap 'rm -f "$counts" "$next"' EXIT

while IFS= read -r file; do
  printf '%s\t%s\n' "$(wc -l < "$file")" "$file" >> "$counts"
done < <(git ls-files '*.rs' 'AGENTS.md')

if ! awk -F'[ \t]+' -v cap="$cap" -v update="$update" -v out="$next" '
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
      } else if (lines < max) {
        if (update) {
          # `.rs` entries drop out at the cap; AGENTS.md has its own budget
          # (the target is 250; it shrinks deliberately, not at the 800 cap).
          if (file == "AGENTS.md" || lines > cap) print file, lines > out
          print "line-budget: " file " " max " -> " lines > "/dev/stderr"
        } else {
          print file, max > out
        }
      } else {
        print file, max > out
      }
    } else if (lines > cap) {
      report("line-budget: new file " file " has " lines " lines (cap " cap ")")
    }
  }
  END {
    for (file in limit) {
      if (!(file in seen)) {
        report("line-budget: " file " is gone (run --update)")
        if (!update) print file, limit[file] > out
      }
    }
    exit bad ? 1 : 0
  }
' "$list" "$counts"; then
  exit 1
fi

if [ "$update" = 1 ]; then
  mv "$next" "$list"
  echo "line-budget: updated $list"
fi
