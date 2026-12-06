#!/usr/bin/env python3
"""Optional real-material parity check for the course expert.

Compares the Rust course commands against the clipgen reference analysis for
the felt-foundations shoot. The harness needs the reference analysis,
transcripts and (for the audio check) verify.json, plus the checked-in
fixtures recorded from the reference; it never executes the reference JS.
Run it manually, never in the install gate.

    CLIPGEN=~/clip-generator scripts/course-parity.py
    CLIPGEN_ANALYSIS=/path/to/analysis scripts/course-parity.py

There is no home-directory default: point at the reference explicitly.

Missing reference material exits 2 by default so an automated caller cannot
mistake a skip for a pass; pass `--allow-skip` to exit 0 instead. Sections
whose artifacts are absent (pickup sheet, verify/visuals, audio) are skipped
individually and still exit 2 unless `--allow-skip`. `NILE_COURSE_BIN` reuses
that binary as-is; `--no-build` reuses the default binary as-is.

Covered:
  * outline fields and the full step report (catalog, scope, briefs, insert
    reasons) against `fixtures/course-steps.json`
  * pickup shoot list Markdown
  * coverage classification replayed from the reference hits, signals, step
    evidence and visuals
  * per-shoot audio clipping verdicts from `fixtures/course-audio.json`
  * the materials mic cells and clipping summary rendered from that map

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

FIXTURES = Path(__file__).resolve().parent / "fixtures"
STEPS_FIXTURE = FIXTURES / "course-steps.json"
AUDIO_FIXTURE = FIXTURES / "course-audio.json"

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
BUILD = True
SKIPPED: list[str] = []


def skip(message: str) -> None:
    """Report a missing prerequisite; CI can opt into a clean skip."""
    sys.stdout.flush()
    print(f"course-parity: {message}", file=sys.stderr)
    raise SystemExit(0 if ALLOW_SKIP else 2)


def skip_section(message: str) -> None:
    """Skip one check but keep running the others."""
    sys.stdout.flush()
    print(f"course-parity: skipped {message}", file=sys.stderr)
    SKIPPED.append(message)


def read_text(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except UnicodeDecodeError as error:
        fail(f"{path} is not UTF-8: {error}")
    except OSError as error:
        fail(f"cannot read {path}: {error}")


def load(path: Path):
    try:
        with path.open(encoding="utf-8") as handle:
            return json.load(handle)
    except UnicodeDecodeError as error:
        fail(f"{path} is not UTF-8: {error}")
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


def fixture_cases(path: Path, env: str, shape: type) -> object | None:
    """Load a versioned fixture, or None when an unset default is absent."""
    if not path.is_file():
        if os.environ.get(env) is not None:
            fail(f"{env} not found: {path}")
        return None
    fixture = load(path)
    if fixture.get("version") != 1:
        fail(f"{path} has unsupported version {fixture.get('version')!r}")
    cases = fixture.get("cases")
    if not isinstance(cases, shape):
        fail(f"{path} must carry a cases {shape.__name__}")
    return cases


def build_binary(root: Path) -> None:
    # Always build: an incremental no-op is cheap, a stale binary silently
    # invalidates the parity result.
    print("course-parity: building course expert", file=sys.stderr)
    run(["cargo", "build", "-q", "-p", "course-expert"], cwd=root)


def outline_and_steps(binary: Path, analysis: Path, note: Path) -> None:
    reference = load(analysis / "outline.json")
    outline = json.loads(run([str(binary), "outline", "--note", str(note)]).stdout)
    if len(reference["items"]) != len(outline["items"]):
        fail(f"outline item count {len(outline['items'])} != {len(reference['items'])}")
    for want, got in zip(reference["items"], outline["items"]):
        for field in FIELDS:
            if want.get(field) != got.get(field):
                fail(f"outline {want['id']}.{field} differs")
    print("course-parity: outline matches")

    fixture = Path(os.environ.get("COURSE_STEPS_FIXTURE", STEPS_FIXTURE)).expanduser()
    expected = fixture_cases(fixture, "COURSE_STEPS_FIXTURE", list)
    if expected is None:
        skip_section(f"steps ({fixture} missing)")
        return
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
    expected_path = analysis / "pickup-shoot-list.md"
    if not expected_path.is_file():
        skip_section(f"pickup shoot list ({expected_path} missing)")
        return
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
            if not isinstance(line, dict):
                fail(f"{directory / 'transcript.jsonl'}:{number}: expected an object")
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
    verify = analysis / "verify.json"
    if not verify.is_file():
        skip_section("coverage (verify.json missing)")
        return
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
            {
                key: verdict.get(key)
                for key in ("step", "status", "shoot", "start", "end", "quote", "note")
            }
            for verdict in seen.values()
        ]

    answers = tmp / "answers.json"
    answers.write_text(
        json.dumps([{"answer": {"hits": hits, "signals": signals}}]), encoding="utf-8"
    )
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
        "--visuals",
        str(verify),
    ]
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


def audio(binary: Path, analysis: Path, tmp: Path) -> None:
    verify_path = analysis / "verify.json"
    fixture = Path(os.environ.get("COURSE_AUDIO_FIXTURE", AUDIO_FIXTURE)).expanduser()
    if not verify_path.is_file():
        skip_section("audio (verify.json missing)")
        return
    expected_cases = fixture_cases(fixture, "COURSE_AUDIO_FIXTURE", dict)
    if expected_cases is None:
        skip_section(f"audio ({fixture} missing)")
        return
    audio_map = load(verify_path).get("audio") or {}
    if not audio_map:
        skip_section("audio (verify.json has no audio map)")
        return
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
        expected = expected_cases.get(shoot)
        if expected is None:
            skip_section(f"audio {shoot} (fixture missing)")
            continue
        for field in ("events", "inTakeEvents", "clipping"):
            if actual.get(field) != expected.get(field):
                fail(f"audio {shoot}.{field} differs")
    print("course-parity: audio clipping matches")


def audio_lines(markdown: str) -> tuple[list[str], str | None]:
    """Pull the mic column and the clipping summary from a materials report."""
    mic: list[str] = []
    summary = None
    for line in markdown.splitlines():
        if line.startswith("| S"):
            cells = [cell.strip() for cell in line.strip().strip("|").split("|")]
            if len(cells) >= 4:
                mic.append(cells[3])
        elif line.startswith("- MIC 1 clips"):
            summary = line
    return mic, summary


def materials_audio(binary: Path, analysis: Path, tmp: Path) -> None:
    """Render the reference report with the reference audio and compare the mic lines."""
    verify = analysis / "verify.json"
    inventory_ref = analysis / "inventory.json"
    materials_ref = analysis / "COURSE-MATERIALS.md"
    if not verify.is_file():
        skip_section("materials audio (verify.json missing)")
        return
    if not (load(verify).get("audio") or {}):
        skip_section("materials audio (verify.json has no audio map)")
        return
    if not inventory_ref.is_file():
        skip_section("materials audio (inventory.json missing)")
        return
    if not materials_ref.is_file():
        skip_section("materials audio (COURSE-MATERIALS.md missing)")
        return
    coverage = analysis / "coverage.json"
    audio_file = tmp / "audio.json"
    audio_file.write_text(
        run(
            [
                str(binary),
                "audio-coverage",
                "--coverage",
                str(coverage),
                "--verify",
                str(verify),
            ]
        ).stdout,
        encoding="utf-8",
    )

    reference = load(analysis / "inventory.json")
    shoots = []
    for key, shoot in (reference.get("shoots") or {}).items():
        duration = shoot.get("mediaDuration", 0)
        shoots.append(
            {
                "shoot": key,
                "cameras": [
                    {
                        "number": 1,
                        "duration": f"{round(float(duration) * 1000)}/1000",
                        "liveness": "live",
                    }
                ]
                if shoot.get("isos")
                else [],
                "mics": [{"number": 1}],
                "sync": {"aligned": True},
            }
        )
    inventory = tmp / "inventory.json"
    inventory.write_text(json.dumps({"shoots": shoots}), encoding="utf-8")

    materials = json.loads(
        run(
            [
                str(binary),
                "materials",
                "--coverage",
                str(coverage),
                "--inventory",
                str(inventory),
                "--verify",
                str(verify),
                "--audio",
                str(audio_file),
                "--generated-at",
                "reference",
            ]
        ).stdout
    )["markdown"]
    actual = audio_lines(materials)
    expected = audio_lines(read_text(analysis / "COURSE-MATERIALS.md"))
    if actual != expected:
        fail(f"materials audio differs: {actual} != {expected}")
    print("course-parity: materials audio matches")


def main() -> None:
    global ALLOW_SKIP, BUILD
    SKIPPED.clear()
    for argument in sys.argv[1:]:
        if argument == "--allow-skip":
            ALLOW_SKIP = True
        elif argument == "--no-build":
            BUILD = False
        else:
            fail(
                f"unknown argument {argument!r}; "
                "usage: course-parity.py [--allow-skip] [--no-build]"
            )

    root = Path(__file__).resolve().parent.parent
    clipgen_env = os.environ.get("CLIPGEN")
    analysis_env = os.environ.get("CLIPGEN_ANALYSIS")
    if analysis_env:
        analysis = Path(analysis_env).expanduser()
    elif clipgen_env:
        analysis = (
            Path(clipgen_env).expanduser() / "analysis" / "felt-foundations"
        )
    else:
        skip("set CLIPGEN or CLIPGEN_ANALYSIS to the reference checkout/analysis")
    override = os.environ.get("NILE_COURSE_BIN")
    binary = (
        Path(override).expanduser()
        if override
        else root / "target" / "debug" / "course"
    )
    required = (
        analysis / "outline.json",
        analysis / "coverage.json",
        analysis / "course.json",
    )
    missing = [str(path) for path in required if not path.is_file()]
    if not (analysis / "transcripts").is_dir():
        missing.append(str(analysis / "transcripts"))
    if missing:
        skip(f"missing reference material: {', '.join(missing)}")
    note = load(analysis / "course.json").get("outlineMd") or ""
    if not note or not Path(note).is_file():
        skip("outlineMd missing from course.json or not on disk")

    if override:
        print(f"course-parity: using NILE_COURSE_BIN={binary}", file=sys.stderr)
    elif BUILD:
        build_binary(root)
    else:
        print(f"course-parity: using {binary} without building", file=sys.stderr)

    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        outline_and_steps(binary, analysis, Path(note))
        pickup_list(binary, analysis)
        coverage_replay(binary, analysis, Path(note), tmp)
        audio(binary, analysis, tmp)
        materials_audio(binary, analysis, tmp)
    if SKIPPED:
        sys.stdout.flush()
        print(f"course-parity: partial; skipped {', '.join(SKIPPED)}", file=sys.stderr)
        if not ALLOW_SKIP:
            raise SystemExit(2)
        print("course-parity: ok (optional sections skipped)")
        return
    print("course-parity: ok")


if __name__ == "__main__":
    main()
