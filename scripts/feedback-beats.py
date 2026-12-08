#!/usr/bin/env python3
"""Score a plan against the project's human feedback beats.

Feedback notes are written against a render and name their moment by the words
spoken then. Align each note to the transcript, then compare the plan's camera
at that moment with the approved edit's camera. Overall camera-time parity
hides beat-level agreement: a plan can agree on every important beat and still
lose time to different cut instants. This reports the beats directly.

Usage:
    scripts/feedback-beats.py --show ~/261014_Carnation --clip clip_02 \
        --plan plan.json

`--plan` is the JSON from `clipgen plan` or `scripts/clip-parity.py
--dump-plan`. Notes whose words fall outside the approved window are skipped;
they belong to an older trim.
"""

import argparse
import glob
import json
import re
from fractions import Fraction
from pathlib import Path


def norm(text: str) -> str:
    return re.sub(r"[^a-z0-9]+", " ", text.lower()).strip()


def rational(value) -> float:
    return float(Fraction(str(value)))


class Transcript:
    def __init__(self, path: Path) -> None:
        self.words: list[tuple[float, str]] = []
        parts: list[str] = []
        self.owners: list[tuple[int, int]] = []
        offset = 0
        for line in path.read_text(encoding="utf-8").splitlines():
            for word in json.loads(line).get("words") or []:
                text = norm(word["w"])
                if not text:
                    continue
                self.words.append((float(word["start"]), text))
                parts.append(text)
                self.owners.append((offset, len(self.words) - 1))
                offset += len(text) + 1
        self.joined = " ".join(parts)

    def time_of(self, phrase: str) -> float | None:
        needle = norm(phrase)
        index = self.joined.find(needle) if needle else -1
        if index < 0:
            return None
        owner = None
        for start, position in self.owners:
            if start > index:
                break
            owner = position
        return self.words[owner][0] if owner is not None else None


def plan_cameras(plan: dict) -> list[tuple[float, float, int]]:
    if "portrait" in plan:
        plan = plan["portrait"]
    names = {
        angle.get("asset"): angle.get("asset_name") or ""
        for angle in plan.get("angles") or []
    }
    spans = []
    for action in plan.get("actions") or []:
        if action.get("action") != "paste" or action.get("track") != 0:
            continue
        clip = (action.get("segment") or {}).get("Clip") or {}
        match = re.search(r"CAM\s+(\d+)", names.get(clip.get("asset"), ""))
        if match:
            spans.append(
                (
                    rational(clip["asset_in"]),
                    rational(clip["asset_out"]),
                    int(match.group(1)),
                )
            )
    return spans


def camera_at(spans, when: float) -> int | None:
    for start, end, cam in spans:
        if start <= when < end:
            return cam
    return None


def reference_cameras(meta: dict) -> list[tuple[float, float, int]]:
    end = (meta.get("approved_window") or {}).get("end")
    spans = []
    for window in meta.get("crop_windows") or []:
        start = float(window.get("from") or 0)
        stop = min(float(window.get("to") or 0), float(end)) if end else float(window.get("to") or 0)
        if window.get("cam") is not None and stop > start:
            spans.append((start, stop, int(window["cam"])))
    return spans


def note_time(path: Path, transcript: Transcript) -> float | None:
    said = re.search(
        r'^- said around then: "(.*)"$', path.read_text(encoding="utf-8"), re.M
    )
    return transcript.time_of(said.group(1)) if said else None


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--show", required=True, type=Path)
    parser.add_argument("--clip", required=True)
    parser.add_argument("--plan", required=True, type=Path)
    parser.add_argument("--feedback", type=Path)
    parser.add_argument("--reference-plan", type=Path)
    args = parser.parse_args()

    show = args.show.expanduser()
    transcript = Transcript(show / ".clipgen" / "transcript.jsonl")
    plan = json.loads(args.plan.expanduser().read_text(encoding="utf-8"))
    spans = plan_cameras(plan)
    meta = json.loads((show / "clips" / args.clip / "meta.json").read_text(encoding="utf-8"))
    reference = reference_cameras(meta)
    if args.reference_plan:
        reference = plan_cameras(
            json.loads(args.reference_plan.expanduser().read_text(encoding="utf-8"))
        )
    window = meta.get("approved_window") or {}
    start, end = float(window.get("start", 0)), float(window.get("end", 0))

    feedback = args.feedback or show / "clips" / "feedback"
    rows, skipped = [], 0
    for path in sorted(glob.glob(str(feedback / f"{args.clip}__*.md"))):
        when = note_time(Path(path), transcript)
        if when is None or not (start <= when <= end):
            skipped += 1
            continue
        expected = camera_at(reference, when)
        actual = camera_at(spans, when)
        if expected is None:
            skipped += 1
            continue
        note = re.search(r"— note: \"(.*)\"", Path(path).read_text(encoding="utf-8"))
        rows.append(
            {
                "at": when,
                "reference": expected,
                "plan": actual,
                "ok": actual == expected,
                "note": note.group(1) if note else "",
            }
        )

    matched = sum(1 for row in rows if row["ok"])
    print(f"{args.clip}: {matched}/{len(rows)} human-flagged beats match the approved edit ({skipped} skipped)")
    for row in sorted(rows, key=lambda item: item["at"]):
        mark = "OK  " if row["ok"] else "DIFF"
        plan_cam = f"CAM{row['plan']}" if row["plan"] else "--"
        print(
            f"  {mark} {row['at'] - start:6.2f}s approved=CAM{row['reference']} "
            f"plan={plan_cam:4s} | {row['note'][:70]}"
        )


if __name__ == "__main__":
    main()
