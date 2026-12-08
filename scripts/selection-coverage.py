#!/usr/bin/env python3
"""Compare the technique breadth of selection mines against an approved set.

Exact moment parity is variance-limited, but a selection can still cover the
same techniques. This counts distinct craft terms in the selected quotes and
reports per-mine and pooled coverage against the approved selection. The term
list is a coarse proxy: it measures breadth, not which example was chosen.

Usage:
    scripts/selection-coverage.py --reference approved.json \
        --samples mine1.json mine2.json mine3.json
"""

import argparse
import json
import re

# Coarse craft vocabulary. A term matches as a word prefix ("clip" also counts
# "clipping"), so inflections need no separate entry.
TERMS = [
    "arrange", "attach", "base", "bead", "calyx", "clip", "color", "colour",
    "cup", "curl", "cut", "fold", "foam", "fringe", "glue", "layer", "leaf",
    "leaves", "line", "moss", "paint", "petal", "pinch", "pinking", "place",
    "press", "sepal", "shape", "stack", "stem", "stem wrap", "stretch",
    "strip", "tap", "tape", "thread", "trim", "wire", "wrap",
]


def quotes(path: str) -> list[str]:
    return [clip.get("quote") or "" for clip in json.load(open(path, encoding="utf-8"))["clips"]]


def techniques(texts: list[str]) -> set[str]:
    text = " ".join(texts).lower()
    return {term for term in TERMS if re.search(r"\b" + re.escape(term), text)}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--reference", required=True)
    parser.add_argument("--samples", nargs="+", required=True)
    args = parser.parse_args()

    approved = techniques(quotes(args.reference))
    samples = [techniques(quotes(path)) for path in args.samples]
    print(f"approved: {len(approved)} techniques")
    for index, sample in enumerate(samples):
        print(
            f"  sample {index + 1}: {len(sample)} techniques; "
            f"missing {sorted(approved - sample) or '-'}; "
            f"extra {sorted(sample - approved) or '-'}"
        )
    pooled = set().union(*samples) if samples else set()
    print(
        f"  sample union: {len(pooled)} techniques; "
        f"covers approved {len(approved & pooled)}/{len(approved)}; "
        f"missing {sorted(approved - pooled) or '-'}"
    )


if __name__ == "__main__":
    main()
