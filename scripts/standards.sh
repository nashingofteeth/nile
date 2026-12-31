#!/usr/bin/env bash
# Validate the standards registry against AGENTS.md and docs/pitfalls/*.md.
#
# Usage: scripts/standards.sh [--self-test|--report]
#
# Every list item (bullet, nested bullet, numbered step) in AGENTS.md and
# docs/pitfalls/*.md must have exactly one entry in docs/standards.toml, and
# every scope doc needs at least one rule. `scripts/standards-required.txt`
# locks the rule ids so deleting or renaming a rule fails until the lock is
# updated deliberately. Each rule is classified `enforced` (cites existing
# scripts or a real `#[test]` by `test:path::fn`), `enforceable`, `code-shape`
# or `rationale` (cites an open ticket). Paragraph rules point at a Markdown
# heading slug; bullet rules at `#N` (1-based list item in document order).
# `--report` lists unenforced rules grouped by ticket for /audit; default check
# fails on schema, refs, coverage, dropped rules, stubs or duplicates.
# Requires Python >= 3.11 (stdlib tomllib).
set -euo pipefail
set -f

self_dir=$(cd "$(dirname "$0")" && pwd -P)
self=$self_dir/$(basename "$0")
root=$(cd "${STANDARDS_ROOT:-$self_dir/..}" && pwd -P)

if [ "${1:-}" = "--self-test" ]; then
  tmp=$(mktemp -d)
  trap 'rm -rf "$tmp"' EXIT
  mkdir -p "$tmp/scripts" "$tmp/docs/pitfalls" "$tmp/tickets" "$tmp/bin"
  cp "$0" "$tmp/scripts/standards.sh"
  : > "$tmp/scripts/check.sh"
  printf 'not a test\n' > "$tmp/README.md"
  cat > "$tmp/Cargo.toml" <<'EOF'
[workspace]
members = ["experts/clip"]
EOF
  cat > "$tmp/tickets/T-20261217-standards-invariants.md" <<'EOF'
kind: ticket
status: proposed
area: tooling
branch:
parent:
blocked-by:

# Fixture ticket
EOF
  cat > "$tmp/AGENTS.md" <<'EOF'
# Rules

- First rule.
- Second rule with a continuation
  line.

1. Numbered rule.
EOF
  cat > "$tmp/docs/pitfalls/example.md" <<'EOF'
# Example

- **One rule.** details
  - **Nested rule.** must be covered.
- **Two rule.** more details
EOF
  cat > "$tmp/docs/standards.toml" <<'EOF'
version = 1

[[rule]]
id = "AGENTS.01"
statement = "First rule covers the first item."
kind = "enforced"
doc = "AGENTS.md#1"
enforced_by = ["script:scripts/check.sh"]

[[rule]]
id = "AGENTS.02"
statement = "Second rule covers the second item."
kind = "rationale"
doc = "AGENTS.md#2"
ticket = "T-20261217-standards-invariants"

[[rule]]
id = "AGENTS.03"
statement = "Numbered rule covers ordered list items."
kind = "rationale"
doc = "AGENTS.md#3"
ticket = "T-20261217-standards-invariants"

[[rule]]
id = "AGENTS.rule.paragraph"
statement = "Paragraph rule keeps a heading anchor."
kind = "rationale"
doc = "AGENTS.md#rules"
ticket = "T-20261217-standards-invariants"

[[rule]]
id = "PITFALLS.example.001"
statement = "One rule covers the first bullet."
kind = "enforceable"
doc = "docs/pitfalls/example.md#1"
ticket = "T-20261217-standards-invariants"

[[rule]]
id = "PITFALLS.example.002"
statement = "Nested rule covers the nested bullet."
kind = "enforceable"
doc = "docs/pitfalls/example.md#2"
ticket = "T-20261217-standards-invariants"

[[rule]]
id = "PITFALLS.example.003"
statement = "Two rule covers the second bullet."
kind = "code-shape"
doc = "docs/pitfalls/example.md#3"
ticket = "T-20261217-standards-invariants"
EOF
  cat > "$tmp/scripts/standards-required.txt" <<'EOF'
# Required registry ids; dropping a rule is a standards regression.
AGENTS.01
AGENTS.02
AGENTS.03
AGENTS.rule.paragraph
PITFALLS.example.001
PITFALLS.example.002
PITFALLS.example.003
EOF

  run() { STANDARDS_ROOT="$tmp" "$self" "$@"; }
  run >/dev/null || {
    echo "standards: self-test: valid fixture failed" >&2
    exit 1
  }
  report=$(run --report)
  case "$report" in
    *"T-20261217-standards-invariants: 6"*) ;;
    *)
      echo "standards: self-test: report did not group unenforced rules" >&2
      exit 1
      ;;
  esac

  expect_fail() {
    if run 2>/dev/null; then
      echo "standards: self-test missed: $1" >&2
      exit 1
    fi
  }

  cp "$tmp/docs/standards.toml" "$tmp/registry.keep"
  sed 's|script:scripts/check.sh|script:scripts/gone.sh|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "missing enforced_by script"

  mkdir -p "$tmp/experts/clip/tests" "$tmp/experts/_template/tests"
  cat > "$tmp/experts/clip/tests/run.rs" <<'EOF'
#[test]
fn starts_proposed() {}
fn helper() {}
/// #[test]
/// fn ghost_doc() {}
const GHOST: &str = "#[test] fn ghost_str() {}";
#[test] /* block comment */
fn real_block() {}
#[test]
#[should_panic(expected = "a ] b")]
fn real_panic_attr() {}
EOF
  printf '#[test]\nfn ghost() {}\n' \
    > "$tmp/experts/_template/tests/ghost.rs"
  sed 's|script:scripts/check.sh|test:experts/clip/tests/run.rs::starts_proposed|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  run >/dev/null || {
    echo "standards: self-test: workspace expert test ref was rejected" >&2
    exit 1
  }

  sed 's|script:scripts/check.sh|test:experts/clip/tests/run.rs::ghost|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "test ref names a missing test function"

  sed 's|script:scripts/check.sh|test:experts/clip/tests/run.rs::helper|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "test ref names a non-test helper function"

  sed 's|script:scripts/check.sh|test:experts/clip/tests/run.rs|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "test ref without a test function name"

  for ghost in ghost_doc ghost_str; do
    sed "s|script:scripts/check.sh|test:experts/clip/tests/run.rs::$ghost|" \
      "$tmp/registry.keep" > "$tmp/docs/standards.toml"
    expect_fail "test ref names a comment/string ghost: $ghost"
  done

  for real in real_block real_panic_attr; do
    sed "s|script:scripts/check.sh|test:experts/clip/tests/run.rs::$real|" \
      "$tmp/registry.keep" > "$tmp/docs/standards.toml"
    run >/dev/null || {
      echo "standards: self-test: real test was rejected: $real" >&2
      exit 1
    }
  done

  sed 's|script:scripts/check.sh|test:experts/clip/tests/gone.rs::starts_proposed|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "missing enforced_by workspace expert test"

  sed 's|script:scripts/check.sh|test:experts/_template/tests/ghost.rs::ghost|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "non-workspace expert test ref"

  sed 's|script:scripts/check.sh|test:README.md|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "non-test enforced_by target"

  sed 's|script:scripts/check.sh|script:README.md|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "non-script script target"

  sed 's|T-20261217-standards-invariants|T-20990101-gone|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "dangling ticket"

  mkdir -p "$tmp/tickets/done"
  sed 's|T-20261217-standards-invariants|T-20261217-done-fixture|' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  cat > "$tmp/tickets/done/T-20261217-done-fixture.md" <<'EOF'
kind: ticket
status: done
area: tooling
branch:
parent:
blocked-by:

# Done fixture
EOF
  expect_fail "unenforced rule parked on a done ticket"
  rm -f "$tmp/tickets/done/T-20261217-done-fixture.md"

  sed '/id = "PITFALLS.example.002"/,/^$/d' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "uncovered nested pitfall bullet"

  sed '/id = "AGENTS.03"/,/^$/d' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "uncovered numbered AGENTS item"

  sed 's/id = "AGENTS.02"/id = "AGENTS.01"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "duplicate id"

  sed '/ticket = "T-20261217-standards-invariants"/d' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "unenforced rule without ticket"

  sed 's/kind = "code-shape"/kind = "wibble"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "invalid kind"

  sed 's/statement = "Two rule covers the second bullet."/statement = "1."/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "stub numbered statement"

  sed 's/statement = "Two rule covers the second bullet."/statement = "Handshake."/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "short stub statement"

  sed 's/statement = "Two rule covers the second bullet."/statement = "Five word stub still."/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "five-word stub statement"

  sed 's/statement = "Two rule covers the second bullet."/statement = "Two rule covers the second..."/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "truncated stub statement"

  sed '/id = "PITFALLS.example.003"/,/^$/d' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "dropped required registry rule"

  sed 's/doc = "AGENTS.md#rules"/doc = "AGENTS.md"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "bare doc pointer"

  sed 's/doc = "AGENTS.md#rules"/doc = "AGENTS.md#missing-heading"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "missing heading pointer"

  sed 's/doc = "docs\/pitfalls\/example.md#2"/doc = "docs\/pitfalls\/example.md#1"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "duplicate bullet pointer"

  cp "$tmp/registry.keep" "$tmp/docs/standards.toml"
  sed 's/doc = "AGENTS.md#2"/doc = "AGENTS.md#9"/' \
    "$tmp/registry.keep" > "$tmp/docs/standards.toml"
  expect_fail "doc bullet pointer out of range"

  cp "$tmp/registry.keep" "$tmp/docs/standards.toml"
  printf '#!/bin/sh\nexit 1\n' > "$tmp/bin/python3"
  chmod +x "$tmp/bin/python3"
  out=$(PATH="$tmp/bin:$PATH" STANDARDS_ROOT="$tmp" "$self" 2>&1 || true)
  case "$out" in
    *"Python >=3.11"*) ;;
    *)
      echo "standards: self-test: missing tomllib refusal was unclear" >&2
      exit 1
      ;;
  esac

  rm -f "$tmp/scripts/standards-required.txt"
  out=$(run 2>&1 || true)
  case "$out" in
    *"missing scripts/standards-required.txt"*)
      case "$out" in *NameError*|*Traceback*) echo "standards: self-test: lock error crashed" >&2; exit 1 ;; esac
      ;;
    *) echo "standards: self-test: missing required lock was not reported" >&2; exit 1 ;;
  esac
  printf 'bad id\n' > "$tmp/scripts/standards-required.txt"
  out=$(run 2>&1 || true)
  case "$out" in
    *"invalid id"*) ;;
    *) echo "standards: self-test: malformed required lock was not reported" >&2; exit 1 ;;
  esac

  echo "standards: self-test ok"
  exit 0
fi

mode=check
case "${1:-}" in
  "") ;;
  --report) mode=report ;;
  *) echo "usage: scripts/standards.sh [--self-test|--report]" >&2; exit 2 ;;
esac

if ! command -v python3 >/dev/null 2>&1 \
  || ! python3 -c 'import tomllib' >/dev/null 2>&1; then
  echo "standards: python3 with tomllib (Python >=3.11) is required to read docs/standards.toml" >&2
  exit 1
fi
STANDARDS_ROOT="$root" STANDARDS_MODE="$mode" python3 - <<'PY'
from __future__ import annotations

import os
import re
import sys
import tomllib
from collections import defaultdict
from pathlib import Path

root = Path(os.environ["STANDARDS_ROOT"])
mode = os.environ["STANDARDS_MODE"]
registry = root / "docs" / "standards.toml"
kinds = {"enforced", "enforceable", "code-shape", "rationale"}
id_re = re.compile(r"^[A-Za-z0-9][A-Za-z0-9._-]+$")
ticket_re = re.compile(r"^T-[0-9]{8}-[a-z0-9]+(?:-[a-z0-9]+)*$")
allowed = {"id", "statement", "kind", "doc", "enforced_by", "ticket"}


def list_items(path: Path) -> list[str]:
    lines = path.read_text().splitlines()
    fence = False
    items: list[str] = []
    cur: str | None = None
    for line in lines:
        if line.strip().startswith("```"):
            fence = not fence
            continue
        if fence:
            continue
        if re.match(r"^\s*(?:[-*]|\d+\.)\s+", line):
            if cur is not None:
                items.append(cur)
            cur = line
        elif cur is not None and line.startswith("  ") and line.strip():
            cur += "\n" + line
        elif cur is not None:
            items.append(cur)
            cur = None
    if cur is not None:
        items.append(cur)
    return items


def heading_slugs(path: Path) -> set[str]:
    slugs: set[str] = set()
    for line in path.read_text().splitlines():
        m = re.match(r"^#{1,6}\s+(.*?)\s*$", line)
        if not m:
            continue
        text = re.sub(r"`", "", m.group(1)).lower()
        text = re.sub(r"[^\w\s-]", "", text)
        text = re.sub(r"\s+", "-", text.strip())
        slugs.add(text)
    return slugs


def die(msg: str) -> None:
    print(f"standards: {msg}", file=sys.stderr)


if not registry.is_file():
    print(f"standards: missing {registry}", file=sys.stderr)
    sys.exit(1)
try:
    data = tomllib.loads(registry.read_text())
except tomllib.TOMLDecodeError as exc:
    print(f"standards: invalid TOML: {exc}", file=sys.stderr)
    sys.exit(1)
if data.get("version") != 1:
    die("docs/standards.toml version must be 1")
    sys.exit(1)
rules = data.get("rule")
if not isinstance(rules, list) or not rules:
    die("docs/standards.toml has no [[rule]] entries")
    sys.exit(1)

errors: list[str] = []
required_path = root / "scripts" / "standards-required.txt"
required: set[str] = set()
required_ok = required_path.is_file()
if not required_ok:
    errors.append("missing scripts/standards-required.txt (required rule id lock)")
else:
    for lineno, line in enumerate(required_path.read_text().splitlines(), 1):
        text = line.strip()
        if not text or text.startswith("#"):
            continue
        if not id_re.match(text):
            errors.append(f"scripts/standards-required.txt:{lineno}: invalid id {text!r}")
        elif text in required:
            errors.append(f"scripts/standards-required.txt:{lineno}: duplicate id {text}")
        else:
            required.add(text)

scope = [Path("AGENTS.md")] + sorted(
    p.relative_to(root) for p in (root / "docs" / "pitfalls").glob("*.md")
)
scope_items: dict[str, list[str]] = {}
headings: dict[str, set[str]] = {}
for rel in scope:
    p = root / rel
    if p.is_file():
        scope_items[rel.as_posix()] = list_items(p)
        headings[rel.as_posix()] = heading_slugs(p)

expected: set[tuple[str, int]] = set()
for rel, items in scope_items.items():
    for i in range(1, len(items) + 1):
        expected.add((rel, i))

seen_ids: set[str] = set()
covered: dict[tuple[str, int], str] = {}
unenforced: dict[str, list[tuple[str, str]]] = defaultdict(list)
counts = {k: 0 for k in kinds}

workspace_members: list[str] = []
cargo = root / "Cargo.toml"
if cargo.is_file():
    try:
        manifest = tomllib.loads(cargo.read_text())
    except tomllib.TOMLDecodeError as exc:
        errors.append(f"Cargo.toml: invalid TOML: {exc}")
    else:
        workspace = manifest.get("workspace", {})
        members = workspace.get("members", []) if isinstance(workspace, dict) else []
        if isinstance(members, list):
            workspace_members = [
                member.strip("/") for member in members if isinstance(member, str)
            ]


def workspace_member(path_text: str) -> bool:
    for member in workspace_members:
        if member.endswith("/*"):
            prefix = member[:-1]
            if path_text.startswith(prefix) and "/" in path_text[len(prefix) :]:
                return True
        elif path_text == member or path_text.startswith(member + "/"):
            return True
    return False


def rust_code_only(text: str) -> str:
    """Blank Rust comments and string/char literals, preserving length."""
    out: list[str] = []
    i = 0
    n = len(text)

    def blank(start: int, end: int) -> None:
        for ch in text[start:end]:
            out.append("\n" if ch == "\n" else " ")

    while i < n:
        if text.startswith("//", i):
            end = text.find("\n", i)
            end = n if end == -1 else end
            blank(i, end)
            i = end
            continue
        if text.startswith("/*", i):
            depth = 1
            j = i + 2
            while j < n and depth:
                if text.startswith("/*", j):
                    depth += 1
                    j += 2
                elif text.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            blank(i, j)
            i = j
            continue
        c = text[i]
        prev_ident = i > 0 and (text[i - 1].isalnum() or text[i - 1] == "_")
        raw_start = None
        if not prev_ident:
            if c == "r":
                raw_start = i + 1
            elif c in "bc" and i + 1 < n and text[i + 1] == "r":
                raw_start = i + 2
        if raw_start is not None:
            j = raw_start
            hashes = 0
            while j < n and text[j] == "#":
                hashes += 1
                j += 1
            if j < n and text[j] == '"':
                close = '"' + "#" * hashes
                end = text.find(close, j + 1)
                end = n if end == -1 else end + len(close)
                blank(i, end)
                i = end
                continue
        if c == '"' or (
            c in "bc" and i + 1 < n and text[i + 1] == '"' and not prev_ident
        ):
            start = i
            j = i + (2 if c in "bc" else 1)
            while j < n:
                ch = text[j]
                if ch == "\\":
                    j += 2
                    continue
                if ch == '"':
                    j += 1
                    break
                j += 1
            blank(start, min(j, n))
            i = min(j, n)
            continue
        if c == "b" and i + 1 < n and text[i + 1] == "'" and not prev_ident:
            start = i
            j = i + 2
            if j < n and text[j] == "\\":
                j += 2
                while j < n and text[j] != "'":
                    j += 1
            elif j < n:
                j += 1
            if j < n and text[j] == "'":
                j += 1
            blank(start, j)
            i = j
            continue
        if c == "'":
            j = i + 1
            literal = False
            if j < n and text[j] == "\\":
                k = j + 1
                if k < n and text[k] == "u" and k + 1 < n and text[k + 1] == "{":
                    close_brace = text.find("}", k + 2)
                    k = n if close_brace == -1 else close_brace + 1
                else:
                    k += 1
                if k < n and text[k] == "'":
                    j = k + 1
                    literal = True
            elif j + 1 < n and text[j] != "\n" and text[j + 1] == "'":
                j += 2
                literal = True
            if literal:
                blank(i, j)
                i = j
                continue
        out.append(c)
        i += 1
    return "".join(out)


test_attr_re = re.compile(r"#\s*\[\s*(?:[A-Za-z_][\w:]*::)?test\b[^\]]*\]")
attr_re = re.compile(r"#\s*\[[^\]]*\]\s*")
fn_re = re.compile(
    r"(?:pub(?:\s*\([^)]*\))?\s+)?(?:async\s+)?(?:unsafe\s+)?"
    r"fn\s+([A-Za-z_]\w*)"
)
test_fn_cache: dict[str, set[str]] = {}


def test_fns_in(path_text: str) -> set[str]:
    if path_text not in test_fn_cache:
        text = rust_code_only((root / path_text).read_text())
        names: set[str] = set()
        for m in test_attr_re.finditer(text):
            i = m.end()
            while True:
                while i < len(text) and text[i].isspace():
                    i += 1
                attr = attr_re.match(text, i)
                if attr is None:
                    break
                i = attr.end()
            fn = fn_re.match(text, i)
            if fn is not None:
                names.add(fn.group(1))
        test_fn_cache[path_text] = names
    return test_fn_cache[path_text]

for idx, rule in enumerate(rules, 1):
    label = f"rule {idx}"
    if not isinstance(rule, dict):
        errors.append(f"rule {idx}: not a table")
        continue
    unknown = set(rule) - allowed
    if unknown:
        errors.append(f"{label}: unknown keys {sorted(unknown)}")
    rid = rule.get("id")
    if not isinstance(rid, str) or not id_re.match(rid):
        errors.append(f"{label}: invalid id {rid!r}")
        rid = f"rule {idx}"
    elif rid in seen_ids:
        errors.append(f"{rid}: duplicate id")
    else:
        seen_ids.add(rid)
    statement = rule.get("statement")
    if (
        not isinstance(statement, str)
        or not statement.strip()
        or "\n" in statement
        or len(statement) > 180
    ):
        errors.append(f"{rid}: statement must be one non-empty line <=180 chars")
    elif re.fullmatch(r"\d+\.?", statement.strip()):
        errors.append(f"{rid}: statement must be a rule, not a numbered-list stub")
    elif len(re.findall(r"[A-Za-z0-9]+(?:['’-][A-Za-z0-9]+)*", statement)) < 6:
        errors.append(f"{rid}: statement must be a complete rule, not a short stub")
    elif "..." in statement or "…" in statement:
        errors.append(f"{rid}: statement must be a complete rule, not an ellipsis stub")
    kind = rule.get("kind")
    if kind not in kinds:
        errors.append(f"{rid}: invalid kind {kind!r}")
    else:
        counts[kind] += 1
    doc = rule.get("doc")
    if not isinstance(doc, str) or "#" not in doc:
        errors.append(f"{rid}: doc pointer needs a #bullet or #heading anchor")
    else:
        rel, _, frag = doc.partition("#")
        path = root / rel
        if not path.is_file():
            errors.append(f"{rid}: doc path does not exist: {rel}")
        elif frag.isdigit():
            n = int(frag)
            items = scope_items.get(rel)
            if items is None:
                errors.append(f"{rid}: doc pointer not in registry scope: {doc}")
            elif n < 1 or n > len(items):
                errors.append(f"{rid}: doc bullet {doc} is out of range 1..{len(items)}")
            else:
                key = (rel, n)
                if key in covered:
                    errors.append(
                        f"{rid}: bullet {doc} already covered by {covered[key]}"
                    )
                else:
                    covered[key] = rid
        else:
            if frag not in headings.get(rel, set()):
                errors.append(f"{rid}: doc heading {doc} not found in {rel}")
    refs = rule.get("enforced_by")
    ticket = rule.get("ticket")
    if kind == "enforced":
        if not isinstance(refs, list) or not refs:
            errors.append(f"{rid}: enforced rule needs enforced_by")
        else:
            for ref in refs:
                if not isinstance(ref, str) or ":" not in ref:
                    errors.append(f"{rid}: bad enforced_by entry {ref!r}")
                    continue
                flavor, path_text = ref.split(":", 1)
                target = root / path_text
                if flavor == "script":
                    if (
                        not path_text.startswith("scripts/")
                        or target.suffix not in {".sh", ".py"}
                        or not target.is_file()
                    ):
                        errors.append(
                            f"{rid}: script ref must be an existing scripts/*.sh|py: {ref}"
                        )
                elif flavor == "test":
                    if "::" not in path_text:
                        errors.append(
                            f"{rid}: test ref must name a test function"
                            f" (test:path::fn): {ref}"
                        )
                        continue
                    path_text, _, fn_name = path_text.partition("::")
                    if not re.fullmatch(r"[A-Za-z_]\w*", fn_name):
                        errors.append(f"{rid}: bad test function name in {ref!r}")
                        continue
                    target = root / path_text
                    if (
                        target.suffix != ".rs"
                        or not path_text.startswith(("crates/", "experts/"))
                        or not target.is_file()
                    ):
                        errors.append(
                            f"{rid}: test ref must be an existing crates/** or experts/** .rs test path: {ref}"
                        )
                    else:
                        if path_text.startswith(
                            "experts/"
                        ) and not workspace_member(path_text):
                            errors.append(
                                f"{rid}: test ref is not in a workspace expert member: {ref}"
                            )
                        if fn_name not in test_fns_in(path_text):
                            errors.append(
                                f"{rid}: test function {fn_name!r} is not a"
                                f" #[test] in {path_text}: {ref}"
                            )
                else:
                    errors.append(
                        f"{rid}: enforced_by must be script: or test:, got {ref!r}"
                    )
        if ticket is not None:
            errors.append(f"{rid}: enforced rule should not also carry a ticket")
    elif kind in kinds:
        if not isinstance(ticket, str) or not ticket_re.match(ticket):
            errors.append(f"{rid}: {kind} rule needs a ticket id")
        else:
            if not (
                (root / "tickets" / f"{ticket}.md").is_file()
                or (root / "tickets" / "done" / f"{ticket}.md").is_file()
            ):
                errors.append(f"{rid}: ticket does not exist: {ticket}")
            elif not (root / "tickets" / f"{ticket}.md").is_file():
                errors.append(
                    f"{rid}: open {kind} rule cites done ticket {ticket};"
                    " reassign an open ticket"
                )
            unenforced[ticket].append((rid, kind))
        if refs:
            errors.append(f"{rid}: non-enforced rule should not carry enforced_by")

anchored_docs: set[str] = set()
for rule in rules:
    if isinstance(rule, dict) and isinstance(rule.get("doc"), str) and "#" in rule["doc"]:
        anchored_docs.add(rule["doc"].partition("#")[0])
for rel in scope:
    rel_text = rel.as_posix()
    if rel_text not in anchored_docs:
        errors.append(f"{rel_text}: no registry rule points at this doc")

if required_ok:
    for rid in sorted(required - seen_ids):
        errors.append(f"{rid}: required rule dropped from docs/standards.toml")
    for rid in sorted(seen_ids - required):
        errors.append(f"{rid}: rule missing from scripts/standards-required.txt")

for key in sorted(expected - set(covered)):
    errors.append(f"uncovered list item: {key[0]}#{key[1]}")

if errors:
    for err in errors:
        print(f"standards: {err}", file=sys.stderr)
    print(f"standards: {len(errors)} error(s)", file=sys.stderr)
    sys.exit(1)

total = len(rules)
summary = (
    f"{counts['enforced']} enforced, {counts['enforceable']} enforceable, "
    f"{counts['code-shape']} code-shape, {counts['rationale']} rationale"
)
print(f"standards: {total} rules ({summary})")
if mode == "report":
    print("standards: unenforced rules by ticket:")
    for ticket in sorted(unenforced):
        ids = unenforced[ticket]
        print(f"  {ticket}: {len(ids)}")
        for rid, kind in ids:
            print(f"    {rid} [{kind}]")
else:
    print(f"standards: ok ({total} rules; use --report for unenforced ids)")
PY
