#!/usr/bin/env python3
"""Route human feedback notes to camera, crop or wording actions with Jev.

The directives stage needs to know what each note is asking for. Keyword rules
are brittle; this asks Jev one concrete choice per note (the note sits inline in
its question) and writes a routed report the feedback/directives step can use.

    OPENCODE_API_KEY=... scripts/jev-route-feedback.py \
        --show ~/261014_Carnation --out routed.json

`--answers FILE` replays a fixture for tests.
"""

import argparse
import glob
import json
import os
import re
import sys
import urllib.request
from collections import Counter

ENDPOINT = "https://opencode.ai/inference/go/systemone/v1/systemone"
CHOICES = [
    {"value": "camera_angle", "description": "asks for a different camera or angle, or says the current angle is wrong"},
    {"value": "crop_framing", "description": "asks to move, centre, or resize the crop or framing"},
    {"value": "words_or_other", "description": "asks to remove or change words, fix a jump cut, or another non-camera non-crop edit"},
]


def notes(show):
    out = []
    for path in sorted(glob.glob(os.path.join(show, "clips", "feedback", "*.md"))):
        text = open(path, encoding="utf-8").read()
        note = re.search(r'— note: "([^"]*)"', text)
        if not note:
            continue
        out.append(
            {
                "id": os.path.basename(path)[:-3],
                "note": note.group(1),
            }
        )
    return out


def ask_jev(items, model, timeout):
    key = os.environ.get("OPENCODE_API_KEY")
    if not key:
        sys.exit("OPENCODE_API_KEY is required for a live Jev call")
    questions = {
        f"note_{index}": {
            "type": "choice",
            "instructions": f"What change does this edit note ask for? Note: {item['note']}",
            "choices": CHOICES,
        }
        for index, item in enumerate(items)
    }
    body = json.dumps(
        {"model": model, "state": "Routing human edit notes for a craft video.", "questions": questions}
    ).encode()
    request = urllib.request.Request(
        ENDPOINT,
        data=body,
        headers={"Authorization": f"Bearer {key}", "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=timeout) as response:
        return json.load(response).get("answers") or {}


def probability(answer, value):
    raw = answer.get("probabilities")
    if isinstance(raw, dict):
        return float(raw.get(value, 0.0))
    if isinstance(raw, list):
        for item in raw:
            if str(item.get("value")) == value:
                return float(item.get("probability", 0.0))
    return 1.0 if answer.get("choice") == value else 0.0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--show", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--model", default="jev-1.14")
    parser.add_argument("--answers")
    parser.add_argument("--timeout", type=float, default=60.0)
    args = parser.parse_args()

    items = notes(os.path.expanduser(args.show))
    answers = (
        json.load(open(args.answers, encoding="utf-8"))
        if args.answers
        else ask_jev(items, args.model, args.timeout)
    )
    routes = []
    for index, item in enumerate(items):
        answer = answers.get(f"note_{index}") or {}
        routes.append(
            {
                **item,
                "route": answer.get("choice"),
                "p": {
                    choice["value"]: round(probability(answer, choice["value"]), 3)
                    for choice in CHOICES
                },
            }
        )
    counts = Counter(route["route"] for route in routes)
    json.dump({"notes": routes, "counts": dict(counts)}, open(args.out, "w"), indent=1)
    print(f"{len(routes)} notes routed -> {args.out} ({dict(counts)})")


if __name__ == "__main__":
    main()
