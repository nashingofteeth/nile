#!/usr/bin/env bash
# Read-only code measurements for the parity-locked reduction plan
# (T-20261212-code-reduction-parity): per-crate production/test lines, the
# public surface, dead-code allowances and the worst production functions.
#
# Not part of scripts/check.sh: it is a reporting tool, so it may use python3
# (already required by the sidecar tests). It writes only to stdout. Keep the
# output stable so two runs can be diffed.
set -euo pipefail
cd "$(dirname "$0")/.."

if ! command -v python3 >/dev/null 2>&1; then
  echo "measure-code: python3 is required for the function scan" >&2
  exit 2
fi

python3 - <<'PY'
import os
import re
import subprocess
from collections import defaultdict

ROOT = os.getcwd()


def git(*args):
    return subprocess.run(
        ["git", *args], check=True, capture_output=True, text=True
    ).stdout.strip()


FILES = [p for p in git("ls-files", "*.rs").splitlines() if os.path.exists(p)]


def code_lines(lines):
    return sum(1 for line in lines if line.strip() and not line.strip().startswith("//"))


def inline_test_start(lines):
    """The first `#[cfg(test)] mod tests {` block, or None for an external one."""
    for i, line in enumerate(lines):
        if line.strip() != "#[cfg(test)]":
            continue
        j = i + 1
        while j < len(lines) and not lines[j].strip():
            j += 1
        if j < len(lines) and lines[j].strip().startswith("mod tests {"):
            return i
    return None


def is_test_path(path):
    name = os.path.basename(path)
    return "/tests/" in path or name == "tests.rs" or name.endswith("_tests.rs")


def strip_noncode(source):
    """Blank out comments and string/char literals, preserving newlines.

    A brace scanner that sees a JSON string or a help constant counts braces
    that are not code; this is the minimal Rust lexer needed to avoid that.
    Raw strings (`r#"…"#`) and char literals are handled; lifetimes are not
    confused with chars.
    """
    out = []
    i = 0
    n = len(source)
    while i < n:
        if source.startswith("//", i):
            j = source.find("\n", i)
            j = n if j == -1 else j
            out.append(" " * (j - i))
            i = j
        elif source.startswith("/*", i):
            depth = 1
            j = i + 2
            while j < n and depth:
                if source.startswith("/*", j):
                    depth += 1
                    j += 2
                elif source.startswith("*/", j):
                    depth -= 1
                    j += 2
                else:
                    j += 1
            out.append("".join("\n" if c == "\n" else " " for c in source[i:j]))
            i = j
        elif source[i] == "r" and re.match(r'r#*"', source[i:]):
            match = re.match(r'r(#+)?"', source[i:])
            hashes = match.group(1) or ""
            end = '"' + hashes
            j = source.find(end, i + len(match.group(0)))
            j = n if j == -1 else j + len(end)
            out.append("".join("\n" if c == "\n" else " " for c in source[i:j]))
            i = j
        elif source[i] == '"':
            j = i + 1
            while j < n:
                if source[j] == "\\":
                    j += 2
                elif source[j] == '"':
                    j += 1
                    break
                else:
                    j += 1
            out.append("".join("\n" if c == "\n" else " " for c in source[i:j]))
            i = j
        elif source[i] == "'":
            match = re.match(r"'(?:\\.|[^\\'])'", source[i:])
            if match is None:
                out.append(source[i])
                i += 1
            else:
                j = i + len(match.group(0))
                out.append(" " * (j - i))
                i = j
        else:
            out.append(source[i])
            i += 1
    return "".join(out)


def functions(source):
    clean = strip_noncode(source)
    for match in re.finditer(r"\bfn\s+([A-Za-z_][A-Za-z0-9_]*)", clean):
        brace = clean.find("{", match.end())
        if brace == -1 or ";" in clean[match.end():brace]:
            continue
        depth = 0
        j = brace
        while j < len(clean):
            if clean[j] == "{":
                depth += 1
            elif clean[j] == "}":
                depth -= 1
                if depth == 0:
                    break
            j += 1
        if depth != 0:
            continue
        start = source.count("\n", 0, match.start()) + 1
        end = source.count("\n", 0, j + 1) + 1
        yield (end - start + 1, start, match.group(1))


def scanner_self_check():
    """Exercise the brace scanner on a synthetic source, independent of the repo."""
    filler = "".join("    let _x = 1;\n" for _ in range(105))
    fixture = (
        "// fn commented() {\n"
        "fn long_one() {\n"
        f"{filler}"
        "}\n"
        "fn prototype(x: u32);\n"
        "fn short_one() {\n"
        '    let _s = "}";\n'
        "    /* } */\n"
        "}\n"
    )
    found = [(length, name) for length, _, name in functions(fixture)]
    if (len(found), found) != (2, [(107, "long_one"), (4, "short_one")]):
        raise SystemExit(
            f"measure-code: scanner self-check failed: {found!r}"
        )


scanner_self_check()


def group(path):
    parts = path.split("/")
    if len(parts) > 1 and parts[0] in ("crates", "experts"):
        return "/".join(parts[:2])
    return "other"


stats = defaultdict(lambda: {"files": 0, "raw": 0, "prod": 0, "test": 0})
pub_items = defaultdict(int)
allow_dead = 0
cfg_attr = 0
worst = []
seen = set()

for path in FILES:
    with open(path, encoding="utf-8", errors="replace") as handle:
        source = handle.read()
    lines = source.splitlines()
    crate = group(path)
    raw = len(lines)
    code = code_lines(lines)
    start = inline_test_start(lines)
    if is_test_path(path):
        prod, test = 0, code
    elif start is not None:
        test = code_lines(lines[start:])
        prod = code - test
    else:
        prod, test = code, 0

    entry = stats[crate]
    entry["files"] += 1
    entry["raw"] += raw
    entry["prod"] += prod
    entry["test"] += test

    prod_text = "\n".join(lines[: start if start is not None else len(lines)])
    pub_items[crate] += len(
        re.findall(
            r"^\s*pub\s+(?:fn|struct|enum|trait|const|static|type)\b",
            prod_text,
            re.MULTILINE,
        )
    )
    allow_dead += source.count("#[allow(dead_code)]")
    cfg_attr += source.count('cfg_attr(not(feature = "tui"), allow(dead_code))')

    if is_test_path(path):
        continue
    for length, line, name in functions(prod_text):
        seen.add((path, name))
        if length >= 100:
            worst.append((length, path, line, name))

worst.sort(key=lambda row: (-row[0], row[1], row[2]))
if ("crates/nle-cli/src/main.rs", "main") not in seen:
    raise SystemExit("measure-code: function scan missed crates/nle-cli/src/main.rs")

print("# nile code measurement")
print(f"# commit: {git('rev-parse', '--short', 'HEAD')}")
print()
print(f"{'group':<24} {'files':>5} {'raw':>7} {'prod':>7} {'test':>7}")
total = {"files": 0, "raw": 0, "prod": 0, "test": 0}
crates_total = {"files": 0, "raw": 0, "prod": 0, "test": 0}
for crate in sorted(stats):
    row = stats[crate]
    for key in total:
        total[key] += row[key]
        if not crate.startswith(("experts/", "other")):
            crates_total[key] += row[key]
    print(f"{crate:<24} {row['files']:>5} {row['raw']:>7} {row['prod']:>7} {row['test']:>7}")
print(
    f"{'total':<24} {total['files']:>5} {total['raw']:>7} "
    f"{total['prod']:>7} {total['test']:>7}"
)
print(
    f"{'crates total':<24} {crates_total['files']:>5} {crates_total['raw']:>7} "
    f"{crates_total['prod']:>7} {crates_total['test']:>7}"
)
print()
print(f"public items: {sum(pub_items.values())}")
for crate in sorted(pub_items):
    print(f"  {crate:<24} {pub_items[crate]}")
print(f"allow(dead_code): {allow_dead}")
print(f'cfg_attr(not(feature = "tui")): {cfg_attr}')

budget = subprocess.run(
    ["./scripts/line-budget.sh"], capture_output=True, text=True
)
print(f"line-budget: {'ok' if budget.returncode == 0 else 'FAILED'}")
if budget.returncode != 0:
    print(budget.stderr, end="")

print()
print("largest production functions (>=100 lines)")
for length, path, line, name in worst[:20]:
    print(f"  {length:>4}  {path}:{line}  fn {name}")
PY
