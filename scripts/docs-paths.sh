#!/usr/bin/env bash
# Fail when docs name a repo path that no longer exists.
#
# Usage: scripts/docs-paths.sh [--self-test]
#
# Scans AGENTS.md, README.md, PLAN.md, docs/**/*.md and scripts/review/*.md
# for backticked words, Markdown link targets and plain root-relative paths.
# A path is checked when it names repo content:
#
#   crates/... scripts/... docs/... tests/... fixtures/... .github/...
#   nle-core/src/... (a crate-relative path = crates/nle-core/...)
#   src/... tests/... (resolved against every crate)
#   bare module names (edl.rs, edit/speed.rs) resolved under crates/**/src
#
# Globs and braces must match at least one file (`behaviour_*.rs`,
# `wire_{call,catalog}.rs`). Directories are fine (`preview/`, `graph/`).
# Runtime state (`nile.json`, `.nile/<stem>/`, `demo-sandbox/`, bare `cache/`)
# is not repo content and is ignored, as are URLs, placeholders (`<stem>`) and
# non-path spans. A bare directory name is only checked if it exists, because
# `cache/`, `analysis/` and friends can be runtime dirs.
set -euo pipefail
set -f # never let a doc glob touch the working tree

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${DOCS_PATH_GUARD_ROOT:-$self_dir/..}" && pwd -P)
cd "$root"

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/crates/nle-core/src/edit" "$tmp/crates/nle-protocol/tests"
  mkdir -p "$tmp/crates/nle-cli/tests" "$tmp/docs"
  : > "$tmp/crates/nle-core/src/edl.rs"
  : > "$tmp/crates/nle-core/src/edit/speed.rs"
  : > "$tmp/crates/nle-protocol/tests/wire_call.rs"
  : > "$tmp/crates/nle-protocol/tests/wire_catalog.rs"
  : > "$tmp/crates/nle-cli/tests/behaviour_one.rs"
  : > "$tmp/docs/ok.md"
  cat > "$tmp/AGENTS.md" <<'EOF'
Read `crates/nle-core/src/edl.rs`, `edit/speed.rs` and `docs/ok.md`.
Globs: `crates/nle-core/src/edit/*.rs`, `crates/nle-protocol/tests/wire_{call,catalog}.rs`.
Bare: `behaviour_*.rs`.
EOF
  DOCS_PATH_GUARD_ROOT=$tmp "$self" >/dev/null || {
    echo "docs-paths: self-test rejected a valid path" >&2
    exit 1
  }
  cat >> "$tmp/AGENTS.md" <<'EOF'
Gone: `crates/nle-core/src/gone.rs`.
EOF
  if DOCS_PATH_GUARD_ROOT=$tmp "$self" >/dev/null 2>&1; then
    echo "docs-paths: self-test did not catch a stale path" >&2
    exit 1
  fi
  sed -i.bak '$d' "$tmp/AGENTS.md"
  cat >> "$tmp/AGENTS.md" <<'EOF'
Gone glob: `crates/nle-core/src/gone_*.rs`.
EOF
  if DOCS_PATH_GUARD_ROOT=$tmp "$self" >/dev/null 2>&1; then
    echo "docs-paths: self-test did not catch a stale glob" >&2
    exit 1
  fi
  echo "docs-paths: self-test ok"
  exit 0
fi

docs=()
for f in AGENTS.md README.md PLAN.md; do
  [ -f "$f" ] && docs+=("$f")
done
if [ -d docs ]; then
  while IFS= read -r f; do docs+=("$f"); done \
    < <(find docs -type f -name '*.md' | LC_ALL=C sort)
fi
if [ -d scripts/review ]; then
  while IFS= read -r f; do docs+=("$f"); done \
    < <(find scripts/review -maxdepth 1 -type f -name '*.md' | LC_ALL=C sort)
fi
if [ "${#docs[@]}" = 0 ]; then
  echo "docs-paths: no docs found under $root" >&2
  exit 1
fi

files=$(mktemp)
trap 'rm -f "$files"' EXIT
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  git ls-files -z --cached --others --exclude-standard | tr '\0' '\n' \
    | LC_ALL=C sort > "$files"
else
  find . -type f -not -path './.git/*' | sed 's|^\./||' | LC_ALL=C sort > "$files"
fi

bad=0
reported=0

# One expansion level at a time, so nested braces work too.
expand_braces() {
  local pat=$1 item
  if [[ $pat =~ ^([^{}]*)\{([^{}]*)\}(.*)$ ]]; then
    local pre=${BASH_REMATCH[1]} inner=${BASH_REMATCH[2]} post=${BASH_REMATCH[3]}
    local IFS=,
    for item in $inner; do
      expand_braces "$pre$item$post"
    done
  else
    printf '%s\n' "$pat"
  fi
}

# A pattern matches a file directly or a directory with at least one file.
match_pattern() {
  local pat=$1 f
  while IFS= read -r f; do
    # shellcheck disable=SC2254 # the pattern is the point
    case "$f" in
      $pat | $pat/*) return 0 ;;
    esac
  done < "$files"
  return 1
}

candidate_matches() {
  local pat=$1 p
  while IFS= read -r p; do
    match_pattern "$p" && return 0
  done < <(expand_braces "$pat")
  return 1
}

report() {
  printf '%s:%s: stale repo path: %s\n' "$2" "$3" "$1" >&2
  bad=$((bad + 1))
  reported=$((reported + 1))
}

check_token() {
  local token=$1 file=$2 line=$3 plain=${4:-0}
  local candidates=() required=1 match

  # Strip shell quoting, `path::symbol`, `path:12` and trailing punctuation.
  token=${token#./}
  token=${token%%::*}
  if [[ $token =~ ^(.+):[0-9]+$ ]]; then token=${BASH_REMATCH[1]}; fi
  while :; do
    case $token in
      *, | *. | *';' | *: | *')' | *']') token=${token%?} ;;
      *) break ;;
    esac
  done
  token=${token%\"}
  token=${token%\'}

  case $token in
    "" | *[\<\>…\$=]* | ~* | /* | -* | *://* | *..*) return 0 ;;
  esac
  if [ "$plain" = 1 ]; then
    case $token in
      crates/* | scripts/* | docs/* | tests/* | fixtures/* | .github/* | .cargo/* | .opencode/*) ;;
      nle-core/* | nle-cli/* | nle-ffmpeg/* | nle-protocol/* | src/*) ;;
      *) return 0 ;;
    esac
  fi
  case $token in
    demo-sandbox/* | .nile/* | cache/* | analysis/products/* | .worktrees/* | .review/*) return 0 ;;
  esac

  if [[ $token == */ ]]; then
    token=${token%/}
    case $token in
      crates/* | scripts/* | docs/* | fixtures/* | .github/* | .cargo/* | .opencode/*)
        candidates=("$token") ;;
      nle-core/* | nle-cli/* | nle-ffmpeg/* | nle-protocol/*)
        candidates=("crates/$token") ;;
      src/*) candidates=("crates/*/src/${token#src/}") ;;
      tests/*) candidates=("$token" "crates/*/tests/${token#tests/}") ;;
      */*) candidates=("$token" "crates/*/src/$token" "crates/*/tests/$token" "crates/*/$token") ;;
      *) candidates=("$token" "*/$token") required=0 ;;
    esac
  else
    case $token in
      crates/* | scripts/* | docs/* | fixtures/* | .github/* | .cargo/* | .opencode/*)
        candidates=("$token") ;;
      nle-core/* | nle-cli/* | nle-ffmpeg/* | nle-protocol/*)
        candidates=("crates/$token") ;;
      src/*) candidates=("crates/*/src/${token#src/}") ;;
      tests/*) candidates=("$token" "crates/*/tests/${token#tests/}") ;;
      Cargo.toml | Cargo.lock | README.md | PLAN.md | AGENTS.md | LICENSE | demo.sh | .gitignore)
        candidates=("$token") ;;
      */*)
        case $token in
          *.rs | *.sh | *.md | *.toml | *.yml | *.yaml) ;;
          *) return 0 ;;
        esac
        candidates=("$token" "crates/*/src/$token" "crates/*/tests/$token" "crates/*/$token")
        ;;
      *.*)
        [[ $token == *.rs && $token != .* ]] || return 0
        candidates=("$token" "crates/*/src/$token" "crates/*/src/**/$token"
          "crates/*/tests/$token" "crates/*/tests/**/$token")
        ;;
      *) return 0 ;;
    esac
  fi

  for match in "${candidates[@]}"; do
    candidate_matches "$match" && return 0
  done
  if [ "$required" = 1 ]; then
    report "$1" "$file" "$line"
  fi
  return 0
}

for doc in "${docs[@]}"; do
  line_no=0
  # shellcheck disable=SC2094 # check_token reads the file list, never $doc
  while IFS= read -r line; do
    line_no=$((line_no + 1))
    rest=$line
    # Backticked words.
    while [[ $rest == *'`'*'`'* ]]; do
      rest=${rest#*\`}
      span=${rest%%\`*}
      rest=${rest#*\`}
      for word in $span; do
        check_token "$word" "$doc" "$line_no"
      done
    done
    # Markdown link targets: [text](path), ignoring URLs and anchors.
    rest=$line
    while [[ $rest =~ \]\(([^\)]+)\) ]]; do
      target=${BASH_REMATCH[1]}
      whole=${BASH_REMATCH[0]}
      rest=${rest#*"$whole"}
      case $target in
        \#* | *://* | mailto:*) continue ;;
      esac
      target=${target%%#*}
      check_token "$target" "$doc" "$line_no"
    done
    # Plain root-relative paths (cheap; bare filenames stay backtick-only).
    # Mask backtick spans and link targets so each path is checked once.
    plain=$line
    masked=
    while [[ $plain == *'`'* ]]; do
      masked=$masked${plain%%\`*}
      plain=${plain#*\`}
      if [[ $plain == *'`'* ]]; then
        plain=${plain#*\`}
      fi
    done
    plain=$masked$plain
    masked=
    while [[ $plain =~ \]\(([^\)]+)\) ]]; do
      masked=$masked${plain%%"${BASH_REMATCH[0]}"*}
      plain=${plain#*"${BASH_REMATCH[0]}"}
    done
    plain=$masked$plain
    while [[ $plain =~ [^[:space:]\(\)\[\]\`]+ ]]; do
      word=${BASH_REMATCH[0]}
      plain=${plain#*"$word"}
      check_token "$word" "$doc" "$line_no" 1
    done
  done < "$doc"
done

if [ "$bad" != 0 ]; then
  echo "docs-paths: $reported stale path(s); fix the docs or the code" >&2
  exit 1
fi
echo "docs-paths: ok"
