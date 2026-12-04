#!/usr/bin/env python3
"""Optional real-material parity check for the course expert.

Compares the Rust course commands against the clipgen reference analysis for
the felt-foundations shoot. The harness needs a local clipgen checkout, its
reference analysis, transcripts and (for the audio check) verify.json; run it
manually, never in the install gate.

    CLIPGEN=~/clip-generator scripts/course-parity.py
    CLIPGEN_ANALYSIS=/path/to/analysis scripts/course-parity.py

Missing reference material exits 2 by default so an automated caller cannot
mistake a skip for a pass; pass `--allow-skip` to exit 0 instead.

Covered:
  * outline fields and the full step report (catalog, scope, briefs, insert
    reasons) against the clipgen JS
  * pickup shoot list Markdown
  * coverage classification replayed from the reference hits, signals, step
    evidence and visuals
  * per-shoot audio clipping verdicts from verify.json

Intentional differences:
  * The model map/steps passes are not replayed: their prompt-hash caches are
    hashed differently (u64 vs SHA-1), so a fresh model call is the only way to
    exercise them. This harness starts from the reference's merged answers.
  * Delivery `unclearTeach` comes from the separate transcript-verdicts pass,
    which `classify-map` does not consume, so `delivery` is not compared.
  * Every answer is replayed under one `--shoot`; classification does not read
    the hit's own shoot, so statuses and step results still match.
"""
from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

FIELDS = (
    "id",
    "section",
    "title",
    "detail",
    "keywords",
    "expect",
)
CLASSIFICATION_FIELDS = (
    "status",
    "underlying",
    "spoken",
    "demo",
    "clarity",
    "flags",
    "reasons",
    "hasTeach",
    "hasClearTeach",
    "demoStyle",
    "stepResult",
    "visual",
)


def fail(message: str) -> None:
    raise SystemExit(f"course-parity: {message}")


ALLOW_SKIP = False


def skip(message: str) -> None:
    """Report a missing optional prerequisite; CI can opt into a clean skip."""
    print(f"course-parity: {message}", file=sys.stderr)
    raise SystemExit(0 if ALLOW_SKIP else 2)


def read_text(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except OSError as error:
        fail(f"cannot read {path}: {error}")


def load(path: Path):
    try:
        with path.open(encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as error:
        fail(f"cannot read {path}: {error}")
    except json.JSONDecodeError as error:
        fail(f"{path} is not JSON: {error}")


def run(args: list[str], **kwargs) -> subprocess.CompletedProcess:
    try:
        result = subprocess.run(args, capture_output=True, text=True, **kwargs)
    except OSError as error:
        fail(f"{args[0]} failed to start: {error}")
    if result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip()
        fail(f"{' '.join(args)} failed: {detail}")
    return result


def node_module(source: str) -> str:
    return run(["node", "--input-type=module", "-e", source]).stdout


def build_binary(root: Path) -> None:
    # Always build: an incremental no-op is cheap, a stale binary silently
    # invalidates the parity result.
    print("course-parity: building course expert", file=sys.stderr)
    run(["cargo", "build", "-q", "-p", "course-expert"], cwd=root)


def outline_and_steps(binary: Path, analysis: Path, clipgen: Path, note: Path) -> None:
    reference = load(analysis / "outline.json")
    outline = json.loads(run([str(binary), "outline", "--note", str(note)]).stdout)
    if len(reference["items"]) != len(outline["items"]):
        fail(f"outline item count {len(outline['items'])} != {len(reference['items'])}")
    for want, got in zip(reference["items"], outline["items"]):
        for field in FIELDS:
            if want.get(field) != got.get(field):
                fail(f"outline {want['id']}.{field} differs")
    print("course-parity: outline matches")

    steps_js = clipgen / "clipgen" / "lib" / "course" / "steps.js"
    source = (
        "import fs from 'fs';\n"
        "import { pathToFileURL } from 'url';\n"
        f"const {{stepsFor, scopeFor, briefFor, insertReasonFor}} = "
        f"await import(pathToFileURL({json.dumps(str(steps_js))}).href);\n"
        f"const outline=JSON.parse(fs.readFileSync({json.dumps(str(analysis / 'outline.json'))},'utf8'));\n"
        "console.log(JSON.stringify(outline.items.map((item)=>({\n"
        "  id: item.id,\n"
        "  steps: stepsFor(item),\n"
        "  scope: scopeFor(item),\n"
        "  brief: briefFor(item.id, item),\n"
        "  insertReason: insertReasonFor(item.id, item),\n"
        "}))));\n"
    )
    expected = json.loads(node_module(source))
    actual = json.loads(run([str(binary), "steps", "--note", str(note)]).stdout)
    if len(expected) != len(actual):
        fail(f"steps item count {len(actual)} != {len(expected)}")
    for want, got in zip(expected, actual):
        if want["id"] != got["id"]:
            fail(f"steps id {got['id']} != {want['id']}")
        for field in ("steps", "scope", "brief", "insertReason"):
            if want[field] != got.get(field):
                fail(f"steps {want['id']}.{field} differs")
    print("course-parity: steps match")


def pickup_list(binary: Path, analysis: Path) -> None:
    actual = json.loads(
        run(
            [
                str(binary),
                "pickup-list",
                "--coverage",
                str(analysis / "coverage.json"),
                "--evidence-prefix",
                "evidence",
            ]
        ).stdout
    )["markdown"]
    expected = read_text(analysis / "pickup-shoot-list.md")
    if actual != expected:
        fail("pickup shoot list differs")
    print("course-parity: pickup shoot list matches")


def transcript_map(analysis: Path) -> dict[str, list[dict]]:
    transcripts = {}
    for directory in sorted((analysis / "transcripts").iterdir()):
        if not directory.is_dir():
            continue
        lines = []
        for number, raw in enumerate(
            read_text(directory / "transcript.jsonl").splitlines(), start=1
        ):
            if not raw.strip():
                continue
            try:
                line = json.loads(raw)
            except json.JSONDecodeError as error:
                fail(f"{directory / 'transcript.jsonl'}:{number}: {error}")
            if {"start", "end", "text"} <= line.keys():
                lines.append(
                    {"start": line["start"], "end": line["end"], "text": line["text"]}
                )
        transcripts[directory.name] = lines
    if not transcripts:
        fail(f"no transcripts under {analysis / 'transcripts'}")
    return transcripts


def coverage_replay(
    binary: Path, analysis: Path, note: Path, tmp: Path
) -> None:
    coverage = load(analysis / "coverage.json")
    items = coverage.get("items", {})
    hits: list[dict] = []
    signals: list[dict] = []
    verdicts: dict[str, list[dict]] = {}
    for item_id, item in items.items():
        hits.extend(item.get("hits") or [])
        signals.extend(item.get("signals") or [])
        result = item.get("stepResult") or {}
        seen: dict[str, dict] = {}
        for verdict in (
            (result.get("evidence") or [])
            + (result.get("inserts") or [])
            + (result.get("deferred") or [])
            + (result.get("missing") or [])
            + (result.get("dropped") or [])
        ):
            seen[verdict["step"]] = verdict
        verdicts[item_id] = [
            {key: verdict.get(key) for key in ("step", "status", "shoot", "start", "end", "quote", "note")}
            for verdict in seen.values()
        ]

    answers = tmp / "answers.json"
    answers.write_text(json.dumps([{"answer": {"hits": hits, "signals": signals}}]), encoding="utf-8")
    step_file = tmp / "verdicts.json"
    step_file.write_text(json.dumps(verdicts), encoding="utf-8")
    transcript_file = tmp / "transcript.json"
    transcript_file.write_text(json.dumps(transcript_map(analysis)), encoding="utf-8")

    command = [
        str(binary),
        "classify-map",
        "--shoot",
        next(iter(coverage.get("shoots") or {}), "reference"),
        "--answers",
        str(answers),
        "--note",
        str(note),
        "--transcript",
        str(transcript_file),
        "--verdicts",
        str(step_file),
    ]
    verify = analysis / "verify.json"
    if verify.is_file():
        command += ["--visuals", str(verify)]
    actual = json.loads(run(command).stdout)

    if actual.get("counts") != coverage.get("counts"):
        fail(f"coverage counts {actual.get('counts')} != {coverage.get('counts')}")
    for item_id, want in items.items():
        got = actual["items"].get(item_id)
        if got is None:
            fail(f"coverage item {item_id} missing")
        for field in CLASSIFICATION_FIELDS:
            if got.get(field) != want.get(field):
                fail(f"coverage {item_id}.{field} differs")
    print("course-parity: coverage classification matches")


def audio(binary: Path, analysis: Path, clipgen: Path, tmp: Path) -> None:
    verify = load(analysis / "verify.json")
    audio_map = verify.get("audio") or {}
    if not audio_map:
        skip("verify.json has no audio map to check")
    inventory_js = clipgen / "clipgen" / "lib" / "course" / "inventory.js"
    for shoot in audio_map:
        seconds_file = tmp / "seconds.json"
        seconds_file.write_text(
            json.dumps(audio_map[shoot].get("seconds", [])), encoding="utf-8"
        )
        actual = json.loads(
            run(
                [
                    str(binary),
                    "audio-verify",
                    "--seconds",
                    str(seconds_file),
                    "--coverage",
                    str(analysis / "coverage.json"),
                    "--shoot",
                    shoot,
                ]
            ).stdout
        )
        source = (
            "import fs from 'fs';\n"
            "import { pathToFileURL } from 'url';\n"
            f"const {{groupClipEvents, clipEventsInTakes, clipVerdict}} = "
            f"await import(pathToFileURL({json.dumps(str(inventory_js))}).href);\n"
            f"const coverage=JSON.parse(fs.readFileSync({json.dumps(str(analysis / 'coverage.json'))},'utf8'));\n"
            f"const seconds=JSON.parse(fs.readFileSync({json.dumps(str(seconds_file))},'utf8'));\n"
            f"const shoot={json.dumps(shoot)};\n"
            "const takes=Object.values(coverage.items ?? {}).flatMap((x)=>[\n"
            "  ...(x.hits ?? []).filter((h)=>h.shoot===shoot && (h.kind==='teach'||h.kind==='demo'))\n"
            "    .map((h)=>({item:x.id,title:x.title,start:h.start,end:h.end})),\n"
            "  ...(x.stepResult?.evidence ?? []).filter((s)=>s.shoot===shoot)\n"
            "    .map((s)=>({item:x.id,title:x.title,start:s.start,end:s.end ?? s.start + 10})),\n"
            "]);\n"
            "const events=groupClipEvents(seconds);\n"
            "const inTakes=clipEventsInTakes(events,takes);\n"
            "console.log(JSON.stringify({events,inTakeEvents:inTakes,clipping:clipVerdict(events,inTakes)}));\n"
        )
        expected = json.loads(node_module(source))
        for field in ("events", "inTakeEvents", "clipping"):
            if actual.get(field) != expected.get(field):
                fail(f"audio {shoot}.{field} differs")
    print("course-parity: audio clipping matches")


def main() -> None:
    global ALLOW_SKIP
    for argument in sys.argv[1:]:
        if argument == "--allow-skip":
            ALLOW_SKIP = True
        else:
            fail(f"unknown argument {argument!r}; usage: course-parity.py [--allow-skip]")

    root = Path(__file__).resolve().parent.parent
    clipgen = Path(os.environ.get("CLIPGEN", Path.home() / "clip-generator")).expanduser()
    analysis = Path(
        os.environ.get("CLIPGEN_ANALYSIS", clipgen / "analysis" / "felt-foundations")
    ).expanduser()
    binary = Path(
        os.environ.get("NILE_COURSE_BIN", root / "target" / "debug" / "course")
    ).expanduser()

    required = (
        analysis / "outline.json",
        analysis / "coverage.json",
        analysis / "pickup-shoot-list.md",
        analysis / "verify.json",
        analysis / "course.json",
        analysis / "transcripts",
        clipgen / "clipgen" / "lib" / "course" / "steps.js",
        clipgen / "clipgen" / "lib" / "course" / "inventory.js",
    )
    missing = [str(path) for path in required if not path.exists()]
    if missing:
        skip(f"missing reference material: {', '.join(missing)}")
    note = load(analysis / "course.json").get("outlineMd") or ""
    if not note or not Path(note).is_file():
        skip("outlineMd missing from course.json or not on disk")
    if not load(analysis / "verify.json").get("audio"):
        skip("verify.json has no audio map to check")

    build_binary(root)
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        outline_and_steps(binary, analysis, clipgen, Path(note))
        pickup_list(binary, analysis)
        coverage_replay(binary, analysis, Path(note), tmp)
        audio(binary, analysis, clipgen, tmp)
    print("course-parity: ok")


if __name__ == "__main__":
    main()
