#!/usr/bin/env bash
# Work items: one Markdown file per todo/ticket/plan under `tickets/`.
#
# Usage:
#   scripts/tickets.sh check            validate every ticket (the gate)
#   scripts/tickets.sh list [filter]    one line per open item
#   scripts/tickets.sh new KIND SLUG    scaffold tickets/T-YYYYMMDD-SLUG.md
#   scripts/tickets.sh --self-test      test the guard itself
#
# Filters: --open (default), --active, --area AREA.
# The contract is `tickets/README.md`; the scaffold is `tickets/_template.md`.
# Ticket bodies are exempt from docs-paths (planned paths may not exist yet),
# but every `T-...` reference in the repo docs must resolve.
set -euo pipefail
set -f # never let a blocked-by value glob the working tree

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${TICKETS_ROOT:-$self_dir/..}" && pwd -P)
cd "$root"

id_re='^T-[0-9]{8}-[a-z0-9]+(-[a-z0-9]+)*$'
ref_re='T-[0-9]{8}-[a-z0-9]+(-[a-z0-9]+)*'
slug_re='^[a-z0-9]+(-[a-z0-9]+)*$'
kinds='todo ticket plan'
statuses='proposed active blocked review done dropped'

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

die() {
  printf 'tickets: %s\n' "$*" >&2
  exit 2
}

usage() {
  cat >&2 <<'EOF'
usage: scripts/tickets.sh <command>
  check                          validate every ticket (the gate)
  list [--open|--active] [--area AREA]
  new KIND SLUG                  scaffold tickets/T-YYYYMMDD-SLUG.md
  --self-test                    test this script
See tickets/README.md for the contract.
EOF
}

# Trim leading and trailing whitespace (bash 3.2-safe).
trim() {
  local s=$1
  s=${s#"${s%%[![:space:]]*}"}
  s=${s%"${s##*[![:space:]]}"}
  printf '%s' "$s"
}

# Tracked plus untracked-but-not-ignored tickets, so `new` then `check` works
# before `git add`. A temp tree (the self-test) uses find.
ticket_files() {
  if [ -e .git ] && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    git ls-files -z --cached --others --exclude-standard -- tickets \
      | tr '\0' '\n'
  else
    find tickets -type f 2>/dev/null || true
  fi | grep -E '\.md$' \
     | grep -v -E '(^|/)(README|_template)\.md$' \
     | LC_ALL=C sort || true
}

field() {
  awk -v key="$1" '
    index($0, key ":") == 1 {
      sub("^" key ":[ \t]*", "")
      sub("[ \t]+#.*", "")
      print
      exit
    }
  ' "$2"
}

has_section() {
  grep -q -E "^## $1[[:space:]]*$" "$2"
}

err() {
  printf '%s:%s: %s\n' "$1" "$2" "$3" >&2
  fails=$((fails + 1))
}

check() {
  local fails=0 file base name line nr key val title kind status area branch
  local parent blocked in_done k_kind k_status k_area k_branch k_parent
  local k_blocked total done_count dropped active hit ref rest tf ln
  local list=$work/list ids=$work/ids refs=$work/refs reffiles=$work/reffiles
  local active_file=$work/active done_file=$work/done dropped_file=$work/dropped

  : > "$ids"
  : > "$refs"
  : > "$active_file"
  : > "$done_file"
  : > "$dropped_file"
  ticket_files > "$list"

  [ -f tickets/_template.md ] \
    || err tickets/_template.md 1 "missing scaffold (see tickets/README.md)"

  # Pass 1: id shape and uniqueness.
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    base=${file##*/}
    name=${base%.md}
    if ! [[ $name =~ $id_re ]]; then
      err "$file" 1 "name must be T-YYYYMMDD-slug.md (got $base)"
      continue
    fi
    if grep -Fxq "$name" "$ids"; then
      err "$file" 1 "duplicate ticket id $name"
    else
      printf '%s\n' "$name" >> "$ids"
    fi
  done < "$list"

  # Pass 2: header, sections and placement.
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    nr=0
    kind='' status='' area='' branch='' parent='' blocked='' title=''
    in_done=0
    k_kind=0 k_status=0 k_area=0 k_branch=0 k_parent=0 k_blocked=0

    # shellcheck disable=SC2094 # err only prints; it never writes $file
    while IFS= read -r line || [ -n "$line" ]; do
      nr=$((nr + 1))
      case $line in
        '# '*) title=${line#'# '}; break ;;
        '#'*) break ;;
        '') continue ;;
        *:*)
          key=${line%%:*}
          val=${line#*:}
          val=${val%%[[:space:]]#*}
          val=$(trim "$val")
          case $key in
            kind)
              [ "$k_kind" = 0 ] || err "$file" "$nr" "duplicate key 'kind'"
              k_kind=1; kind=$val ;;
            status)
              [ "$k_status" = 0 ] || err "$file" "$nr" "duplicate key 'status'"
              k_status=1; status=$val ;;
            area)
              [ "$k_area" = 0 ] || err "$file" "$nr" "duplicate key 'area'"
              k_area=1; area=$val ;;
            branch)
              [ "$k_branch" = 0 ] || err "$file" "$nr" "duplicate key 'branch'"
              k_branch=1; branch=$val ;;
            parent)
              [ "$k_parent" = 0 ] || err "$file" "$nr" "duplicate key 'parent'"
              k_parent=1; parent=$val ;;
            blocked-by)
              [ "$k_blocked" = 0 ] || err "$file" "$nr" "duplicate key 'blocked-by'"
              k_blocked=1; blocked=$val ;;
            *)
              err "$file" "$nr" "unknown header key '$key'" ;;
          esac ;;
        *)
          err "$file" "$nr" "header line is not 'key: value'" ;;
      esac
    done < "$file"

    [ -n "$title" ] || err "$file" 1 "missing '# <title>' heading"
    [ "$k_kind" = 1 ] || err "$file" 1 "missing header key 'kind'"
    [ "$k_status" = 1 ] || err "$file" 1 "missing header key 'status'"
    [ "$k_area" = 1 ] || err "$file" 1 "missing header key 'area'"

    if [ "$k_kind" = 1 ]; then
      case " $kinds " in
        *" $kind "*) ;;
        *) err "$file" 1 "kind '$kind' must be one of: $kinds" ;;
      esac
    fi
    if [ "$k_status" = 1 ]; then
      case " $statuses " in
        *" $status "*) ;;
        *) err "$file" 1 "status '$status' must be one of: $statuses" ;;
      esac
    fi
    if [ "$k_area" = 1 ]; then
      case $area in
        tooling | docs) ;;
        *)
          [ -f "docs/pitfalls/$area.md" ] \
            || err "$file" 1 "area '$area' has no docs/pitfalls/$area.md" ;;
      esac
    fi

    case $status in
      active | review)
        [ -n "$branch" ] || err "$file" 1 "status '$status' needs a 'branch'" ;;
    esac

    case $file in
      tickets/done/*/*)
        err "$file" 1 "must live directly under tickets/ or tickets/done/"
        in_done=1 ;;
      tickets/done/*) in_done=1 ;;
      tickets/*/*)
        err "$file" 1 "must live directly under tickets/ or tickets/done/"
        in_done=0 ;;
      tickets/*) in_done=0 ;;
      *)
        err "$file" 1 "must live directly under tickets/ or tickets/done/"
        in_done=0 ;;
    esac
    case $status in
      done | dropped)
        [ "$in_done" = 1 ] \
          || err "$file" 1 "status '$status' must live in tickets/done/" ;;
      *)
        [ "$in_done" = 0 ] \
          || err "$file" 1 "tickets/done/ holds only done|dropped" ;;
    esac

    case $kind in
      ticket)
        has_section Acceptance "$file" \
          || err "$file" 1 "kind: ticket needs '## Acceptance'" ;;
      plan)
        has_section Plan "$file" \
          || err "$file" 1 "kind: plan needs '## Plan'" ;;
    esac
    case $status in
      done | dropped)
        has_section Outcome "$file" \
          || err "$file" 1 "status '$status' needs '## Outcome'" ;;
    esac

    [ -n "$parent" ] && printf '%s|%s\n' "$file" "$parent" >> "$refs"
    [ -n "$blocked" ] && printf '%s|%s\n' "$file" "$blocked" >> "$refs"
    if [ "$status" = active ]; then
      printf '%s\n' "$file" >> "$active_file"
    fi
    case $status in
      done) printf '%s\n' "$file" >> "$done_file" ;;
      dropped) printf '%s\n' "$file" >> "$dropped_file" ;;
    esac
  done < "$list"

  # Pass 3: parent/blocked-by ids resolve, and no self-reference.
  while IFS= read -r line; do
    file=${line%%|*}
    val=${line#*|}
    name=${file##*/}; name=${name%.md}
    # shellcheck disable=SC2086 # the comma-separated list is split on purpose
    for ref in ${val//,/ }; do
      if [ "$ref" = "$name" ]; then
        err "$file" 1 "ticket $name cannot reference itself"
      elif ! grep -Fxq "$ref" "$ids"; then
        err "$file" 1 "unknown ticket '$ref'"
      fi
    done
  done < "$refs"

  # Pass 4: every T-... reference in the docs resolves.
  : > "$reffiles"
  for file in PLAN.md AGENTS.md README.md; do
    [ -f "$file" ] && printf '%s\n' "$file" >> "$reffiles"
  done
  if [ -e .git ] && git rev-parse --is-inside-work-tree >/dev/null 2>&1; then
    git ls-files -- docs | grep -E '\.md$' >> "$reffiles" || true
  else
    find docs -type f -name '*.md' 2>/dev/null >> "$reffiles" || true
  fi
  while IFS= read -r hit; do
    tf=${hit%%:*}
    rest=${hit#*:}
    ln=${rest%%:*}
    ref=${rest#*:}
    grep -Fxq "$ref" "$ids" \
      || err "$tf" "$ln" "dangling ticket reference $ref"
  done < <(
    while IFS= read -r file; do
      [ -n "$file" ] || continue
      if [ -f "$file" ]; then
        grep -HnoE "$ref_re" "$file" 2>/dev/null || true
      fi
    done < "$reffiles"
  )

  total=$(wc -l < "$list" | tr -d ' ')
  active=$(wc -l < "$active_file" | tr -d ' ')
  done_count=$(wc -l < "$done_file" | tr -d ' ')
  dropped=$(wc -l < "$dropped_file" | tr -d ' ')

  if [ "$fails" -ne 0 ]; then
    printf 'tickets: %d error(s)\n' "$fails" >&2
    return 1
  fi
  printf 'tickets: %d open, %d active, %d done, %d dropped\n' \
    "$((total - done_count - dropped))" "$active" "$done_count" "$dropped"
}

list() {
  local mode=open area='' file id kind status item_area title
  while [ $# -gt 0 ]; do
    case $1 in
      --open) mode=open ;;
      --active) mode=active ;;
      --area)
        shift
        area=${1:-}
        [ -n "$area" ] || die "--area needs a value" ;;
      *) die "unknown list filter: $1" ;;
    esac
    shift
  done

  printf '%-34s %-6s %-9s %-16s %s\n' ID KIND STATUS AREA TITLE
  while IFS= read -r file; do
    [ -n "$file" ] || continue
    kind=$(field kind "$file")
    status=$(field status "$file")
    item_area=$(field area "$file")
    title=$(awk '/^# / { sub(/^# /, ""); print; exit }' "$file")
    case $mode in
      active) [ "$status" = active ] || continue ;;
      open) case $file in tickets/done/*) continue ;; esac ;;
    esac
    [ -z "$area" ] || [ "$item_area" = "$area" ] || continue
    id=${file##*/}
    id=${id%.md}
    printf '%-34s %-6s %-9s %-16s %s\n' "$id" "$kind" "$status" "$item_area" "$title"
  done < <(ticket_files)
}

new() {
  local kind=$1 slug=$2 id file
  case " $kinds " in
    *" $kind "*) ;;
    *) die "kind must be one of: $kinds" ;;
  esac
  [[ $slug =~ $slug_re ]] \
    || die "slug must be lowercase words, e.g. try-shellcheck"
  [ -f tickets/_template.md ] || die "missing tickets/_template.md"

  id="T-$(date +%Y%m%d)-$slug"
  file="tickets/$id.md"
  if [ -e "$file" ] || [ -e "tickets/done/$id.md" ]; then
    die "ticket $id already exists"
  fi
  mkdir -p tickets
  sed "s/^kind: .*/kind: $kind/" tickets/_template.md > "$file"
  printf '%s\n' "$file"
}

self_test() {
  local tmp id out
  tmp=$work/self
  mkdir -p "$tmp"

  fixture() {
    rm -rf "$tmp/tickets" "$tmp/docs"
    mkdir -p "$tmp/tickets/done" "$tmp/docs/pitfalls"
    : > "$tmp/docs/pitfalls/transitions.md"
    : > "$tmp/PLAN.md"
    : > "$tmp/AGENTS.md"
    : > "$tmp/README.md"
    cp "$self_dir/../tickets/_template.md" "$tmp/tickets/_template.md"
    cat > "$tmp/tickets/T-20260101-good.md" <<'EOF'
kind: ticket          # todo | ticket | plan
status: proposed      # proposed | active | blocked | review | done | dropped
area: transitions
branch:
parent:
blocked-by:

# Good ticket

## Acceptance
- [ ] a test proves it
EOF
  }

  run() { TICKETS_ROOT=$tmp "$self" check >/dev/null 2>&1; }
  expect_pass() {
    if ! run; then
      printf 'tickets: self-test rejected a valid case: %s\n' "$1" >&2
      exit 1
    fi
  }
  expect_fail() {
    if run; then
      printf 'tickets: self-test accepted an invalid case: %s\n' "$1" >&2
      exit 1
    fi
  }
  good=$tmp/tickets/T-20260101-good.md

  fixture
  expect_pass "valid proposed ticket"

  cat > "$tmp/tickets/T-20260101-plan.md" <<'EOF'
kind: plan
status: proposed
area: transitions

# A plan

## Plan
- decide the shape
EOF
  expect_pass "valid plan"

  cat > "$tmp/tickets/done/T-20260102-done.md" <<'EOF'
kind: ticket
status: done
area: transitions
branch: feat/good

# Landed ticket

## Acceptance
- [ ] proved

## Outcome
Landed in abc..def.
EOF
  expect_pass "valid done ticket"

  fixture
  cp "$good" "$tmp/tickets/blend.md"
  expect_fail "bad filename"

  fixture
  sed 's/^status: proposed/status: weird/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "unknown status"

  fixture
  sed 's/^status: proposed/status: active/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "active without a branch"

  fixture
  awk '!/^## Acceptance$/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "ticket without acceptance"

  fixture
  sed 's/^kind: ticket/kind: plan/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "plan without a plan section"

  fixture
  sed 's/^status: proposed/status: done/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "done outside tickets/done"

  fixture
  cp "$good" "$tmp/tickets/done/T-20260101-good.md"
  expect_fail "proposed inside tickets/done"

  fixture
  sed 's/^parent:$/parent: T-20260101-ghost/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "unknown parent"

  fixture
  sed 's/^parent:$/parent: T-20260101-good/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "self-reference"

  fixture
  printf 'See T-20260101-ghost.\n' >> "$tmp/PLAN.md"
  expect_fail "dangling docs reference"

  fixture
  cp "$good" "$tmp/tickets/done/T-20260101-good.md"
  expect_fail "duplicate id"

  fixture
  sed 's/^area: transitions/area: nowhere/' "$good" > "$tmp/x" && mv "$tmp/x" "$good"
  expect_fail "unknown area"

  fixture
  mkdir -p "$tmp/tickets/sub"
  cp "$good" "$tmp/tickets/sub/T-20260101-nested.md"
  expect_fail "nested ticket directory"

  fixture
  cat > "$tmp/tickets/done/T-20260103-dropped.md" <<'EOF'
kind: todo
status: dropped
area: transitions

# Dropped

## Outcome
Not doing it.
EOF
  out=$(TICKETS_ROOT=$tmp "$self" check 2>/dev/null) || {
    printf 'tickets: self-test: a dropped ticket was rejected\n' >&2
    exit 1
  }
  case $out in
    *"0 done, 1 dropped"*) ;;
    *)
      printf 'tickets: self-test: dropped counted as landed: %s\n' "$out" >&2
      exit 1 ;;
  esac

  fixture
  TICKETS_ROOT=$tmp "$self" new todo try-shellcheck >/dev/null
  id="T-$(date +%Y%m%d)-try-shellcheck"
  [ -f "$tmp/tickets/$id.md" ] || {
    printf 'tickets: self-test: new did not scaffold %s\n' "$id" >&2
    exit 1
  }
  if TICKETS_ROOT=$tmp "$self" new todo try-shellcheck >/dev/null 2>&1; then
    printf 'tickets: self-test: new overwrote an existing id\n' >&2
    exit 1
  fi

  echo "tickets: self-test ok"
}

case ${1:-} in
  check) check ;;
  list) shift; list "$@" ;;
  new)
    shift
    if [ $# -ne 2 ]; then
      usage
      exit 2
    fi
    new "$1" "$2" ;;
  --self-test) self_test ;;
  -h | --help) usage; exit 2 ;;
  *)
    [ $# -eq 0 ] || printf 'tickets: unknown command: %s\n' "$1" >&2
    usage
    exit 2 ;;
esac
