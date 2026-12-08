#!/usr/bin/env python3
"""Benchmark transcript-selection mines and their aggregators.

A single mine is one editorial sample. This scores individual mines and the
majority/union aggregates against an approved selection and, with
leave-one-out, against each held-out mine. Boundary IoU measures where a clip
lands; moment recall measures whether the approved moments were retrieved.

Usage:
    scripts/select-bench.py --limit 5 --reference approved.json \
        --samples mine1.json mine2.json mine3.json
"""

import argparse
import json
from fractions import Fraction


def secs(value) -> float:
    return float(Fraction(str(value)))


def load(path: str) -> list[dict]:
    clips = json.load(open(path, encoding="utf-8"))["clips"]
    out = []
    for clip in clips:
        moments = clip.get("moments") or []
        spans = (
            [(secs(m["start"]), secs(m["end"])) for m in moments]
            if moments
            else [(secs(clip["start"]), secs(clip["end"]))]
        )
        out.append(
            {
                "id": clip["id"],
                "spans": spans,
                "start": spans[0][0],
                "end": spans[-1][1],
                "score": clip.get("score") or 0.0,
            }
        )
    return out


def iou(a: tuple[float, float], b: tuple[float, float]) -> float:
    start = max(a[0], b[0])
    end = min(a[1], b[1])
    union = max(a[1], b[1]) - min(a[0], b[0])
    return max(0.0, end - start) / union if union > 0 else 0.0


def set_iou(left: list, right: list) -> float:
    """Symmetric duration-weighted best-match overlap of two moment lists."""

    def one_way(a, b):
        total = sum(end - start for start, end in a)
        if total <= 0:
            return 0.0
        return sum(
            (end - start) * max((iou((start, end), other) for other in b), default=0.0)
            for start, end in a
        ) / total

    return (one_way(left, right) + one_way(right, left)) / 2


def clusters(candidates: list[dict], threshold: float = 0.55) -> list[list[dict]]:
    parent = list(range(len(candidates)))

    def find(index: int) -> int:
        while parent[index] != index:
            parent[index] = parent[parent[index]]
            index = parent[index]
        return index

    for i in range(len(candidates)):
        for j in range(i + 1, len(candidates)):
            if set_iou(candidates[i]["spans"], candidates[j]["spans"]) >= threshold:
                root_i, root_j = find(i), find(j)
                if root_i != root_j:
                    parent[root_j] = root_i
    groups: dict[int, list[dict]] = {}
    for index, candidate in enumerate(candidates):
        groups.setdefault(find(index), []).append(candidate)
    return list(groups.values())


def medoid(group: list[dict]) -> dict:
    return max(
        group,
        key=lambda item: sum(set_iou(item["spans"], other["spans"]) for other in group),
    )


def dedupe(picks: list[dict], limit: int) -> list[dict]:
    chosen = []
    for pick in picks:
        if any(set_iou(pick["spans"], other["spans"]) > 0.3 for other in chosen):
            continue
        chosen.append(pick)
        if len(chosen) >= limit:
            break
    return chosen


def aggregate(candidates: list[dict], limit: int, mode: str) -> list[dict]:
    scored = []
    for group in clusters(candidates):
        support = len({candidate["sample"] for candidate in group})
        pick = medoid(group)
        scored.append((support, pick["score"], pick))
    scored.sort(key=lambda item: (-item[0], -item[1], item[2]["start"]))
    if mode == "majority":
        scored = [item for item in scored if item[0] >= 2]
    return dedupe([item[2] for item in scored], limit)


def score(reference: list[dict], chosen: list[dict]) -> tuple[float, int, int]:
    boundaries = []
    recall = total = 0
    for ref in reference:
        boundaries.append(
            max((set_iou(ref["spans"], clip["spans"]) for clip in chosen), default=0.0)
        )
        for moment in ref["spans"]:
            total += 1
            if max(
                (iou(moment, m) for clip in chosen for m in clip["spans"]),
                default=0.0,
            ) >= 0.5:
                recall += 1
    return (
        sum(boundaries) / len(boundaries) if boundaries else 0.0,
        recall,
        total,
    )


def line(label: str, reference: list[dict], chosen: list[dict]) -> tuple:
    mean, recall, total = score(reference, chosen)
    print(f"  {label:26s} IoU {mean:.2f}  moments {recall}/{total}  clips {len(chosen)}")
    return mean, recall, total


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--limit", type=int, required=True)
    parser.add_argument("--reference", required=True)
    parser.add_argument("--samples", nargs="+", required=True)
    args = parser.parse_args()

    samples = [load(path) for path in args.samples]
    for index, sample in enumerate(samples):
        for candidate in sample:
            candidate["sample"] = index
    approved = load(args.reference)

    print("against the approved reference:")
    for index, sample in enumerate(samples):
        line(f"sample {index + 1}", approved, sample)
    line("majority", approved, aggregate(sum(samples, []), args.limit, "majority"))
    line("union", approved, aggregate(sum(samples, []), args.limit, "union"))

    print("sample-union coverage (any mine, the ceiling for aggregation):")
    hit = total = 0
    for ref in approved:
        best = max(
            (
                set_iou(ref["spans"], candidate["spans"])
                for sample in samples
                for candidate in sample
            ),
            default=0.0,
        )
        for moment in ref["spans"]:
            total += 1
            if max(
                (
                    iou(moment, span)
                    for sample in samples
                    for candidate in sample
                    for span in candidate["spans"]
                ),
                default=0.0,
            ) >= 0.5:
                hit += 1
        print(f"  {ref['id']:8s} best any-mine IoU {best:.2f}")
    print(f"  union recall {hit}/{total} approved spans")

    if len(samples) < 2:
        return
    print("leave-one-out against each held-out sample:")
    for held in range(len(samples)):
        rest = [sample for index, sample in enumerate(samples) if index != held]
        pool = sum(rest, [])
        line(f"held {held + 1}: majority", samples[held], aggregate(pool, args.limit, "majority"))
        line(f"held {held + 1}: union", samples[held], aggregate(pool, args.limit, "union"))
        line(f"held {held + 1}: single", samples[held], rest[0])


if __name__ == "__main__":
    main()
