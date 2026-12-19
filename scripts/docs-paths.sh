#!/usr/bin/env bash
# Fail when docs name a repo path that no longer exists.
#
# Usage: scripts/docs-paths.sh [--self-test]
#
# Scans AGENTS.md, README.md, tickets/README.md, docs/**/*.md,
# scripts/review/*.md and .opencode/**/*.md for backticked words, Markdown
# link targets and fenced code blocks. PLAN.md and ticket bodies are exempt:
# a planned path may legitimately not exist yet.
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
# `cache/`, `analysis/` and friends can be runtime dirs. Resolution uses
# tracked files only, so an untracked local file cannot hide a CI failure.
set -euo pipefail
set -f # never let a doc glob touch the working tree

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${DOCS_PATH_GUARD_ROOT:-$self_dir/..}" && pwd -P)
cd "$root"

expect_pass() {
  if ! DOCS_PATH_GUARD_ROOT=$1 "$self" >/dev/null; then
    echo "docs-paths: self-test rejected a valid case" >&2
    exit 1
  fi
}

expect_fail() {
  if DOCS_PATH_GUARD_ROOT=$1 "$self" >/dev/null 2>&1; then
    echo "docs-paths: self-test missed: $2" >&2
    exit 1
  fi
}

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/crates/nle-core/src/edit" "$tmp/crates/nle-protocol/tests"
  mkdir -p "$tmp/crates/nle-cli/tests" "$tmp/docs" "$tmp/.opencode/agents"
  : > "$tmp/crates/nle-core/src/edl.rs"
  : > "$tmp/crates/nle-core/src/edit/speed.rs"
  : > "$tmp/crates/nle-protocol/tests/wire_call.rs"
  : > "$tmp/crates/nle-protocol/tests/wire_catalog.rs"
  : > "$tmp/crates/nle-cli/tests/behaviour_one.rs"
  : > "$tmp/docs/ok.md"
  cat > "$tmp/.opencode/agents/reviewer.md" <<'EOF'
Read `crates/nle-core/src/edl.rs` and `docs/ok.md`.
EOF
  # PLAN.md is a roadmap: its planned paths may not exist yet.
  cat > "$tmp/PLAN.md" <<'EOF'
Planned: `crates/nle-core/src/future.rs`.
EOF
  cat > "$tmp/AGENTS.md" <<'EOF'
Read `crates/nle-core/src/edl.rs`, `crates/nle-core/src/edl.rs:12`,
`crates/nle-core/src/edl.rs:12-20`, `crates/nle-core/src/edl.rs:12,`
and `docs/ok.md#anchor`.
Links: [a](crates/nle-core/src/edl.rs "title"), [b](<crates/nle-core/src/edl.rs>).
Globs: `crates/nle-core/src/edit/*.rs`, `crates/nle-protocol/tests/wire_{call,catalog}.rs`.
Bare: `behaviour_*.rs`.

```sh
nile serve --stdio   # pipe mode for scripts/tests
crates/nle-core/src/edl.rs
```

Prose tokens are not paths: tests/docs scripts/tests src/rec.
EOF
  expect_pass "$tmp"

  cat > "$tmp/.opencode/agents/reviewer.md" <<'EOF'
Gone: `scripts/gone.sh`.
EOF
  expect_fail "$tmp" "stale .opencode path"
  rm "$tmp/.opencode/agents/reviewer.md"

  cat > "$tmp/AGENTS.md" <<'EOF'
```sh
crates/nle-core/src/gone_fenced.rs
```
EOF
  expect_fail "$tmp" "stale fenced path"

  cat > "$tmp/AGENTS.md" <<'EOF'
Gone: `crates/nle-core/src/gone.rs:12-20`.
EOF
  expect_fail "$tmp" "stale suffixed path"

  cat > "$tmp/AGENTS.md" <<'EOF'
[gone](<crates/nle-core/src/gone_link.rs> "title")
EOF
  expect_fail "$tmp" "stale titled link"

  cat > "$tmp/AGENTS.md" <<'EOF'
Gone glob: `crates/nle-core/src/gone_*.rs`.
EOF
  expect_fail "$tmp" "stale glob"

  echo "docs-paths: self-test ok"
  exit 0
fi

docs=()
for f in AGENTS.md README.md tickets/README.md; do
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
if [ -d .opencode ]; then
  while IFS= read -r f; do docs+=("$f"); done \
    < <(find .opencode -type f -name '*.md' | LC_ALL=C sort)
fi
if [ "${#docs[@]}" = 0 ]; then
  echo "docs-paths: no docs found under $root" >&2
  exit 1
fi

files=$(mktemp)
trap 'rm -f "$files"' EXIT
if git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  git ls-files -z --cached | tr '\0' '\n' | LC_ALL=C sort > "$files"
else
  find . -type f -not -path './.git/*' | sed 's|^\./||' | LC_ALL=C sort > "$files"
fi

bad=0
reported=0

# Expand one brace group per pass (docs use flat `{a,b}` groups, not nesting).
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
  local candidates=() required=1 match before

  # Strip `./`, `path::symbol`, `path:12-20`, `path#anchor` and punctuation.
  token=${token#./}
  while :; do
    before=$token
    token=${token%%::*}
    token=${token%%#*}
    if [[ $token =~ ^(.+):[0-9]+(-[0-9]+)?$ ]]; then token=${BASH_REMATCH[1]}; fi
    case $token in
      *, | *. | *';' | *: | *')' | *']' | *'"') token=${token%?} ;;
    esac
    [ "$token" = "$before" ] && break
  done
  token=${token%\'}

  case $token in
    "" | *[\<\>…\$=]* | ~* | /* | -* | *://* | *..*) return 0 ;;
  esac
  if [ "$plain" = 1 ]; then
    case $token in
      crates/* | scripts/* | docs/* | tests/* | fixtures/* | .github/* | .cargo/*) ;;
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
  fence=0
  # shellcheck disable=SC2094 # check_token reads the file list, never $doc
  while IFS= read -r line; do
    line_no=$((line_no + 1))
    trimmed=${line#"${line%%[![:space:]]*}"}
    case $trimmed in
      '```'* | '~~~'*)
        fence=$((1 - fence))
        continue
        ;;
    esac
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
    # Markdown link targets: [text](path "title"), [text](<path>).
    rest=$line
    while [[ $rest =~ \]\(([^\)]+)\) ]]; do
      target=${BASH_REMATCH[1]}
      whole=${BASH_REMATCH[0]}
      rest=${rest#*"$whole"}
      case $target in
        \#* | *://* | mailto:*) continue ;;
      esac
      target=${target%%[[:space:]]*}
      target=${target#<}
      target=${target%>}
      check_token "$target" "$doc" "$line_no"
    done
    # Fenced code blocks hold copy-paste commands and trees; check only
    # root-relative paths there so prose like `tests/docs` stays untouched.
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
    if [ "$fence" = 1 ]; then
      # A shell comment in an example is prose, not a path (`# for scripts/tests`).
      plain=${plain%%#*}
      while [[ $plain =~ [^[:space:]\(\)]+ ]]; do
        word=${BASH_REMATCH[0]}
        plain=${plain#*"$word"}
        check_token "$word" "$doc" "$line_no" 1
      done
    fi
  done < "$doc"
done

if [ "$bad" != 0 ]; then
  echo "docs-paths: $reported stale path(s); fix the docs or the code" >&2
  exit 1
fi
echo "docs-paths: ok"
