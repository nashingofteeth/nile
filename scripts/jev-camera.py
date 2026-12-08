#!/usr/bin/env python3
"""Turn a saved plan into Jev camera decisions for the planner.

The planner applies `--camera-decisions` before crop planning, so the crop
regenerates for the chosen camera. This script finds the only spans worth
asking about -- short CAM 1 spans with little face motion -- sends their words
to Jev, and writes the window file.

Live mode needs an OpenCode Go key in `OPENCODE_API_KEY` (the Console key may
be expired; the Go decision route is the supported one):

    OPENCODE_API_KEY=... scripts/jev-camera.py \
        --plan plan.json --frames cv.json --transcript transcript.jsonl \
        --out decisions.json

`--answers FILE` replays a decision fixture for tests or offline runs.
"""

import argparse
import json
import os
import re
import sys
import urllib.request
from fractions import Fraction

ENDPOINT = "https://opencode.ai/inference/go/systemone/v1/systemone"
CAMERAS = {
    "CAM1": "Two-shot of the presenters at the bench",
    "CAM2": "Stable overhead work view of the hands and material",
    "CAM3": "Tight close-up of the hands and material",
}


def secs(value) -> float:
    return float(Fraction(str(value)))


def plan_spans(plan: dict) -> list[dict]:
    root = plan.get("portrait") or plan
    names = {
        angle.get("asset"): angle.get("asset_name") or ""
        for angle in root.get("angles") or []
    }
    spans = []
    for action in root.get("actions") or []:
        if action.get("action") != "paste" or action.get("track") != 0:
            continue
        clip = (action.get("segment") or {}).get("Clip") or {}
        match = re.search(r"CAM\s+(\d+)", names.get(clip.get("asset"), ""))
        if not match:
            continue
        spans.append(
            {
                "cam": int(match.group(1)),
                "start": secs(clip["asset_in"]),
                "end": secs(clip["asset_out"]),
            }
        )
    return spans


def face_motion(frames: list[dict], start: float, end: float) -> float | None:
    values = [
        row["motion"]["frac"]
        for row in frames
        if row.get("cam") == 1
        and start <= row.get("t", -1) < end
        and row.get("motion")
    ]
    return sum(values) / len(values) if len(values) >= 2 else None


def span_text(words: list[tuple], start: float, end: float) -> str:
    return " ".join(
        text.strip() for a, b, text in words if b > start and a < end
    )


def candidates(plan, frames, words, max_duration, max_motion, min_words):
    out = []
    for span in plan_spans(plan):
        if span["cam"] != 1:
            continue
        if span["end"] - span["start"] >= max_duration:
            continue
        motion = face_motion(frames, span["start"], span["end"])
        if motion is None or motion >= max_motion:
            continue
        text = span_text(words, span["start"], span["end"])
        if len(text.split()) < min_words:
            continue
        out.append({**span, "motion": motion, "text": text})
    return out


def probabilities(answer: dict) -> dict[str, float]:
    raw = answer.get("probabilities")
    if isinstance(raw, dict):
        return {str(k): float(v) for k, v in raw.items()}
    if isinstance(raw, list):
        return {
            str(item.get("value")): float(item.get("probability", 0.0))
            for item in raw
        }
    chosen = answer.get("choice")
    return {str(chosen): 1.0} if chosen is not None else {}


def ask_jev(items, model, key, timeout):
    state = "\n".join(
        f"[{index}] {item['text']}" for index, item in enumerate(items)
    )
    questions = {
        f"span_{index}": {
            "type": "choice",
            "instructions": "Which camera best follows the action in this span?",
            "criteria": CAMERAS,
        }
        for index in range(len(items))
    }
    body = json.dumps(
        {"model": model, "state": state, "questions": questions}
    ).encode()
    request = urllib.request.Request(
        ENDPOINT,
        data=body,
        headers={
            "Authorization": f"Bearer {key}",
            "Content-Type": "application/json",
        },
    )
    with urllib.request.urlopen(request, timeout=timeout) as response:
        payload = json.load(response)
    return payload.get("answers") or {}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--plan", required=True)
    parser.add_argument("--frames", required=True)
    parser.add_argument("--transcript", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--model", default="jev-1.14")
    parser.add_argument("--answers", help="fixture answers instead of a live call")
    parser.add_argument("--max-duration", type=float, default=8.0)
    parser.add_argument("--max-motion", type=float, default=0.07)
    parser.add_argument("--min-words", type=int, default=4)
    parser.add_argument("--min-work", type=float, default=0.8)
    parser.add_argument("--max-face", type=float, default=0.2)
    parser.add_argument("--timeout", type=float, default=60.0)
    args = parser.parse_args()

    plan = json.load(open(args.plan, encoding="utf-8"))
    frames = json.load(open(args.frames, encoding="utf-8"))["frames"]
    words = []
    for line in open(args.transcript, encoding="utf-8"):
        for word in json.loads(line).get("words") or []:
            words.append((float(word["start"]), float(word["end"]), word["w"]))
    items = candidates(
        plan, frames, words, args.max_duration, args.max_motion, args.min_words
    )
    if not items:
        json.dump({"windows": []}, open(args.out, "w"), indent=1)
        print("no low-motion face spans; empty decision file")
        return

    if args.answers:
        answers = json.load(open(args.answers, encoding="utf-8"))
    else:
        key = os.environ.get("OPENCODE_API_KEY")
        if not key:
            sys.exit("OPENCODE_API_KEY is required for a live Jev call")
        answers = ask_jev(items, args.model, key, args.timeout)

    windows = []
    for index, item in enumerate(items):
        answer = answers.get(f"span_{index}") or {}
        probs = probabilities(answer)
        work = probs.get("CAM2", 0.0) + probs.get("CAM3", 0.0)
        if work < args.min_work or probs.get("CAM1", 0.0) > args.max_face:
            continue
        cam = "CAM3" if probs.get("CAM3", 0.0) > probs.get("CAM2", 0.0) else "CAM2"
        windows.append(
            {"from": round(item["start"], 3), "to": round(item["end"], 3), "cam": int(cam[-1])}
        )
    json.dump({"windows": windows}, open(args.out, "w"), indent=1)
    print(f"{len(items)} candidate span(s), {len(windows)} window(s) -> {args.out}")


if __name__ == "__main__":
    main()
