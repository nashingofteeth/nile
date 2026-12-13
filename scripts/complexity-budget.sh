#!/usr/bin/env bash
# Ratchet the shapes the line budget cannot see.
#
# Production Rust only (`crates/`, excluding `tests/` paths and
# `#[cfg(test)]`/`#[cfg(all(test, ...))]` blocks; `cfg(any(test, feature))`
# stays production because the feature build compiles it):
#   - a function longer than its recorded limit (new functions <= 120 lines),
#   - a file with more `pub` items than its recorded count (new files <= 40),
#   - any `#[allow(dead_code)]` beyond the recorded per-file count (new = 0).
#
# Baseline `scripts/complexity-budget.txt` holds `path kind limit` lines
# (`fn:name`, `pub`, `allow`) and may only shrink. `--update` lowers or drops
# entries and refuses to add or raise one, mirroring `line-budget.sh`.
# `--print` dumps the current findings for bootstrapping; `--self-test`
# proves the refusals in a throwaway repository.
set -euo pipefail
cd "$(dirname "$0")/.."

list=scripts/complexity-budget.txt
fn_cap=120
pub_cap=40
mode=check
case "${1:-}" in
  "") ;;
  --update) mode=update ;;
  --print) mode=print ;;
  --self-test) mode=self-test ;;
  *) echo "usage: scripts/complexity-budget.sh [--update|--print|--self-test]" >&2; exit 2 ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

# One awk over every tracked Rust file: emit F (function), P (pub count), A
# (allow count) records. Brace tracking keeps multi-line bodies and test
# modules out of the counts.
scan() {
  git ls-files -z crates | grep -zE '\.rs$' | xargs -0 awk '
    function net(s,   o, c) {
      o = gsub(/\{/, "{", s)
      c = gsub(/\}/, "}", s)
      return o - c
    }
    function code(s) { return (s !~ /^[[:space:]]*$/ && s !~ /^[[:space:]]*\/\//) }
    function flushfn() {
      if (infn) { print "F\t" file "\t" name "\t" count; infn = 0 }
    }
    function finish() {
      flushfn()
      if (prod) print "P\t" file "\t" pub + 0
      print "A\t" file "\t" allow + 0
    }
    FNR == 1 {
      if (file != "") finish()
      file = FILENAME
      prod = (file !~ /\/tests\//)
      pub = 0; allow = 0; infn = 0; skip = 0; cfg = 0; started = 0; depth = 0
    }
    {
      if ($0 ~ /#!?\[allow\(dead_code\)\]/) allow++
      if (!prod) next
      if (skip) {
        if (!started) {
          if ($0 ~ /\{/) { started = 1; depth = net($0) }
          next
        }
        depth += net($0)
        if (depth <= 0) { skip = 0; started = 0 }
        next
      }
      if (cfg) {
        if ($0 ~ /^[[:space:]]*#/) next
        cfg = 0
        if ($0 ~ /(^|[^[:alnum:]_])(mod|impl|trait|fn)([^[:alnum:]_]|$)/) {
          # `mod tests;` names a separate file, already excluded by path.
          if ($0 !~ /;[[:space:]]*$/) {
            skip = 1
            if ($0 ~ /\{/) { started = 1; depth = net($0) }
          }
        }
        next
      }
      # `any(test, feature = "tui")` is a real (feature-gated) production
      # item; only a test-only cfg skips.
      if ($0 ~ /#\[cfg\([^]]*test[^]]*\)\]/ && $0 !~ /any\(/) { cfg = 1; next }
      if (infn) {
        if (code($0)) count++
        depth += net($0)
        if ($0 ~ /\{/) seen = 1
        if (seen && depth <= 0) flushfn()
        next
      }
      if ($0 ~ /^[[:space:]]*pub[[:space:]]+(fn|struct|enum|trait|const|static|type|use|mod|union)([^[:alnum:]_]|$)/) pub++
      if ($0 !~ /^[[:space:]]*\/\// \
          && match($0, /(^|[[:space:]])fn[[:space:]]+[A-Za-z0-9_]+/)) {
        s = substr($0, RSTART, RLENGTH)
        sub(/^.*fn[[:space:]]+/, "", s)
        name = s
        infn = 1; count = 0; depth = 0; seen = 0
        if (code($0)) count++
        depth += net($0)
        if ($0 ~ /\{/) seen = 1
        if (seen && depth <= 0) flushfn()
        next
      }
    }
    END { finish() }
  '
}

findings() { # stdin: scan records; stdout: `path kind value` over a cap
  awk -F'\t' '
    $1 == "F" { kind = "fn:" $3; v = $4; cap = 120 }
    $1 == "P" { kind = "pub"; v = $3; cap = 40 }
    $1 == "A" { kind = "allow"; v = $3; cap = 0 }
    $1 != "" && v > cap { print $2 " " kind " " v }
  ' | sort
}

if [ "$mode" = self-test ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$work" "$tmp"' EXIT
  mkdir -p "$tmp/scripts" "$tmp/crates/x/src"
  cp "$0" "$tmp/scripts/complexity-budget.sh"
  base=$tmp/scripts/complexity-budget.txt
  src=$tmp/crates/x/src/a.rs
  {
    echo 'pub fn long() {'
    i=0
    while [ "$i" -lt 140 ]; do echo "    let x$i = $i;"; i=$((i + 1)); done
    echo '}'
    i=0
    while [ "$i" -lt 41 ]; do echo "pub struct A$i;"; i=$((i + 1)); done
    echo '#[allow(dead_code)]'
    echo 'fn spin() {}'
  } > "$src"
  git -C "$tmp" init -q
  git -C "$tmp" add -A
  run() { (cd "$tmp" && bash scripts/complexity-budget.sh "$@"); }

  # 1. A first baseline cannot be created by --update (only --print seeds it).
  : > "$base"
  if run --update > /dev/null 2> "$tmp/err"; then
    echo "self-test: --update added a baseline" >&2; exit 1
  fi
  grep -q 'refusing to add' "$tmp/err" || { echo "self-test: add refusal missing" >&2; exit 1; }

  # 2. Bootstrap the exact current findings; check passes.
  run --print > "$base"
  run > /dev/null
  cp "$base" "$tmp/exact"

  # 3. A raised limit is refused (and leaves the file alone).
  awk '{ if ($2 == "fn:long") $3 = $3 - 10; print }' "$tmp/exact" > "$base"
  if run --update > /dev/null 2> "$tmp/err"; then
    echo "self-test: --update raised a limit" >&2; exit 1
  fi
  grep -q 'refusing to raise' "$tmp/err" || { echo "self-test: raise refusal missing" >&2; exit 1; }
  cmp -s "$base" "$tmp/exact" && { echo "self-test: refusal rewrote the baseline" >&2; exit 1; }

  # 4. The old baseline still fails the check.
  if run > /dev/null 2>&1; then
    echo "self-test: narrowed baseline passed" >&2; exit 1
  fi

  # 5. A new dead-code allowance fails even with the file's entry present.
  cp "$tmp/exact" "$base"
  printf '#[allow(dead_code)]\nfn scratch() {}\n' >> "$src"
  if run > /dev/null 2>&1; then
    echo "self-test: new allow passed" >&2; exit 1
  fi
  sed -i '$d' "$src"
  sed -i '$d' "$src"

  # 6. Lowering is allowed; --update shrinks the baseline to the current values.
  cp "$tmp/exact" "$base"
  awk '{ if ($2 == "fn:long") $3 = $3 + 10; print }' "$tmp/exact" > "$base"
  run --update > /dev/null
  want=$(awk '$2 == "fn:long" { print $3 }' "$tmp/exact")
  grep -q "fn:long $want" "$base" \
    || { echo "self-test: --update did not lower" >&2; exit 1; }
  echo "complexity-budget: self-test ok"
  exit 0
fi

if [ "$mode" = print ] || [ "$mode" = update ]; then
  scan | findings > "$work/current"
fi

if [ "$mode" = print ]; then
  cat "$work/current"
  exit 0
fi

load_base() {
  : > "$work/base"
  [ -f "$list" ] || return 0
  awk '!/^[[:space:]]*#/ && NF == 3 { print $1 " " $2 "\t" $3 }' "$list" > "$work/base"
}

compare() {
  awk -v fn_cap="$fn_cap" -v pub_cap="$pub_cap" '
    FNR == NR {
      if ($0 !~ /^[[:space:]]*#/ && $0 != "") {
        split($0, k, "\t")
        lim[k[1]] = k[2]
      }
      next
    }
    {
      key = $1 " " $2
      v = $3
      if ($2 == "pub") cap = pub_cap
      else if ($2 == "allow") cap = 0
      else cap = fn_cap
      limit = (key in lim) ? lim[key] : cap
      if (v > limit) {
        printf "%s: %s is %d, limit %d\n", key, $2, v, limit
        bad = 1
      }
    }
    END { exit bad }
  ' "$work/base" "$1"
}

case "$mode" in
  check)
    [ -f "$list" ] || {
      echo "complexity-budget: missing $list (bootstrap with --print)" >&2
      exit 1
    }
    scan > "$work/raw"
    awk -F'\t' '
      $1 == "F" { kind = "fn:" $3; v = $4 }
      $1 == "P" { kind = "pub"; v = $3 }
      $1 == "A" { kind = "allow"; v = $3 }
      $1 != "" { print $2 " " kind " " v }
    ' "$work/raw" | sort > "$work/current"
    load_base
    if ! compare "$work/current" > "$work/fail"; then
      cat "$work/fail" >&2
      echo "complexity-budget: shrink the function/file or update only downwards (--update)" >&2
      exit 1
    fi
    echo "complexity-budget: ok ($(awk '!/^[[:space:]]*#/ && NF == 3' "$list" | wc -l | tr -d ' ') entries)"
    ;;

  update)
    load_base
    refused=0
    while IFS=' ' read -r path kind value; do
      [ -n "${path:-}" ] || continue
      old=$(awk -v p="$path" -v k="$kind" \
        '!/^[[:space:]]*#/ && $1 == p && $2 == k { print $3 }' "$list" 2>/dev/null || true)
      if [ -n "$old" ] && [ "$value" -gt "$old" ]; then
        echo "complexity-budget: refusing to raise $path $kind ($old -> $value)" >&2
        refused=1
      elif [ -z "$old" ]; then
        echo "complexity-budget: refusing to add $path $kind ($value)" >&2
        refused=1
      fi
    done < "$work/current"
    [ "$refused" = 0 ] || exit 1
    {
      echo "# Complexity budget: functions over ${fn_cap} code lines, files over"
      echo "# ${pub_cap} pub items, and dead-code allowances. May only shrink;"
      echo "# regenerate downwards with scripts/complexity-budget.sh --update."
      sort "$work/current"
    } > "$work/next"
    mv "$work/next" "$list"
    echo "complexity-budget: updated $(awk '!/^[[:space:]]*#/ && NF == 3' "$list" | wc -l | tr -d ' ') entries"
    ;;
esac
