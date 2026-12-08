#!/usr/bin/env python3
"""Filter a mined selection with Jev's atomic text checks.

Jev judges three things the selection prompt asks for but the miner often
misses: does the clip open on a complete thought, does it end on the current
step, and are two candidates really the same step? The decision logic stays
here, in code, and Jev only supplies the judgments.

Live mode needs an OpenCode Go key:

    OPENCODE_API_KEY=... scripts/jev-filter-selection.py \
        --selection raw.json --out filtered.json

`--answers FILE` replays a fixture (question name -> answer) for tests.
"""

import argparse
import json
import os
import sys
import urllib.request

ENDPOINT = "https://opencode.ai/inference/go/systemone/v1/systemone"

OPEN = {
    "type": "choice",
    "choices": [
        {"value": "complete", "description": "begins with a subject and a complete instruction or question"},
        {"value": "dangling", "description": "begins with 'And', 'So', or a pronoun like 'it'/'this' with no antecedent"},
    ],
}

END = {
    "type": "choice",
    "choices": [
        {"value": "on_step", "description": "finishes the technique being demonstrated at that moment"},
        {"value": "trails", "description": "continues into outro, arrangement plans, colour choices, an incomplete sentence, or the next step"},
    ],
}

DUPLICATE = {
    "type": "choice",
    "choices": [
        {"value": "same", "description": "both quotes cover the same technique or step"},
        {"value": "different", "description": "the quotes cover different steps"},
    ],
}


def probability(answer: dict, value: str) -> float:
    probabilities = answer.get("probabilities")
    if isinstance(probabilities, dict):
        return float(probabilities.get(value, 0.0))
    if isinstance(probabilities, list):
        for item in probabilities:
            if str(item.get("value")) == value:
                return float(item.get("probability", 0.0))
    return 1.0 if answer.get("choice") == value else 0.0


def questions(clips):
    out = {}
    for index, clip in enumerate(clips):
        quote = clip.get("quote") or ""
        out[f"open_{index}"] = {
            **OPEN,
            "instructions": f"Quote: {quote}\nHow does the quote begin?",
        }
        out[f"end_{index}"] = {
            **END,
            "instructions": f"Quote: {quote}\nHow does the quote end?",
        }
    for i in range(len(clips)):
        for j in range(i + 1, len(clips)):
            out[f"dup_{i}_{j}"] = {
                **DUPLICATE,
                "instructions": (
                    f"FIRST: {clips[i].get('quote') or ''}\n"
                    f"SECOND: {clips[j].get('quote') or ''}\n"
                    "Do these two quotes teach the same step of the build?"
                ),
            }
    return out


def ask_jev(asks, model, timeout):
    key = os.environ.get("OPENCODE_API_KEY")
    if not key:
        sys.exit("OPENCODE_API_KEY is required for a live Jev call")
    body = json.dumps(
        {"model": model, "state": "Selection checks for craft tutorial clips.", "questions": asks}
    ).encode()
    request = urllib.request.Request(
        ENDPOINT,
        data=body,
        headers={"Authorization": f"Bearer {key}", "Content-Type": "application/json"},
    )
    with urllib.request.urlopen(request, timeout=timeout) as response:
        return json.load(response).get("answers") or {}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--selection", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--model", default="jev-1.14")
    parser.add_argument("--answers")
    parser.add_argument("--timeout", type=float, default=60.0)
    parser.add_argument("--drop-below", type=float, default=0.3)
    parser.add_argument("--same-above", type=float, default=0.7)
    args = parser.parse_args()

    data = json.load(open(args.selection, encoding="utf-8"))
    clips = data.get("clips") or []
    asks = questions(clips)
    answers = (
        json.load(open(args.answers, encoding="utf-8"))
        if args.answers
        else ask_jev(asks, args.model, args.timeout)
    )

    checks = {}
    dropped = {}
    for index, clip in enumerate(clips):
        open_answer = answers.get(f"open_{index}") or {}
        end_answer = answers.get(f"end_{index}") or {}
        complete = probability(open_answer, "complete")
        on_step = probability(end_answer, "on_step")
        checks[clip.get("id", index)] = {
            "opens_complete": round(complete, 3),
            "ends_on_step": round(on_step, 3),
        }
        if complete < args.drop_below:
            dropped[index] = "dangling opening"

    for i in range(len(clips)):
        for j in range(i + 1, len(clips)):
            if i in dropped or j in dropped:
                continue
            answer = answers.get(f"dup_{i}_{j}") or {}
            if probability(answer, "same") >= args.same_above:
                loser = j if (clips[i].get("score") or 0) >= (clips[j].get("score") or 0) else i
                dropped.setdefault(loser, "near-duplicate")

    kept = [clip for index, clip in enumerate(clips) if index not in dropped]
    data["clips"] = kept
    data["jev_checks"] = {
        "checks": checks,
        "dropped": [{"id": clips[index].get("id", index), "reason": reason} for index, reason in dropped.items()],
    }
    json.dump(data, open(args.out, "w"), indent=1)
    print(
        f"{len(clips)} candidates -> {len(kept)} kept "
        f"({len(dropped)} dropped) -> {args.out}"
    )


if __name__ == "__main__":
    main()
