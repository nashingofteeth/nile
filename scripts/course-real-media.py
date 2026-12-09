#!/usr/bin/env python3
"""Optional real-media check for the course visual verifier.

Builds or reuses a nile project for one shoot directory, runs `course
inventory`, extracts one item window through `nile frames`, and checks the
visual verdict, contact sheet and (when a face model is selected) the face
note. Needs the shoot media, nile, ffmpeg and the course binary; the face
check also needs OpenCV and an ONNX model.

    COURSE_MEDIA=$SHOW COURSE_QA_DIR=$QA scripts/course-real-media.py
    COURSE_FACE_MODEL=~/clip-generator/sidecars/models/face_detection_yunet_2023mar.onnx \
    COURSE_PYTHON=/tmp/cv-venv/bin/python scripts/course-real-media.py

Environment:
  COURSE_MEDIA       shoot directory (required)
  COURSE_SHOOT       group prefix (default: the media directory name)
  COURSE_QA_DIR      project/cache directory (required)
  COURSE_ITEM        outline item to sample (default skills.template)
  COURSE_WINDOW      sampling window start in seconds (default 50)
  COURSE_PYTHON      CV interpreter (default python3)
  COURSE_FACE_MODEL  explicit YuNet ONNX model; a bad path fails the run
  COURSE_FACE_CAM    face camera (default 1)
  COURSE_WORK_CAMS   two work cameras (default 2,3)
  COURSE_MIN_FACE_SHARE  required CAM face share when checking (default 0.5)
  COURSE_EXPECT_FACE set 1 to require a face without COURSE_FACE_MODEL
  NILE_BIN           nile binary (default target/debug/nile; overrides used as-is)
  NILE_COURSE_BIN    course binary (default target/debug/course; overrides used as-is)

The script runs `cargo build -q -p nile -p course-expert` before the check
unless `--no-build` is passed, so a stale `target/debug` cannot mask a
change. `--no-build` reuses the binaries as-is. `--rebuild` recreates the QA
project after a home/media/nesting/marker safety check (the media is
referenced, never copied).

Missing shoot media, camera files, ffmpeg or the sidecar exits 2
(`--allow-skip` exits 0); a bad explicit `COURSE_PYTHON`, `NILE_BIN`,
`NILE_COURSE_BIN` or `COURSE_FACE_MODEL`, or a build failure, fails (exit 1).
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

MARKER = ".course-real-media.json"


def fail(message: str) -> None:
    raise SystemExit(f"course-real-media: {message}")


def skip(message: str, allow_skip: bool) -> None:
    print(f"course-real-media: {message}", file=sys.stderr)
    raise SystemExit(0 if allow_skip else 2)


def run(args: list[str], **kwargs) -> subprocess.CompletedProcess:
    try:
        result = subprocess.run(args, capture_output=True, text=True, **kwargs)
    except OSError as error:
        fail(f"{args[0]} failed to start: {error}")
    if result.returncode != 0:
        detail = result.stderr.strip() or result.stdout.strip()
        fail(f"{' '.join(args)} failed: {detail}")
    return result


def load(path: Path):
    try:
        with path.open(encoding="utf-8") as handle:
            return json.load(handle)
    except OSError as error:
        fail(f"cannot read {path}: {error}")
    except json.JSONDecodeError as error:
        fail(f"{path} is not JSON: {error}")


def binary(root: Path, env: str, relative: str) -> Path:
    override = os.environ.get(env)
    if override:
        path = Path(override).expanduser()
        if not path.is_file():
            fail(f"{env} not found: {path}")
        return path
    path = root / relative
    if not path.is_file():
        fail(f"cannot build {relative}")
    return path


def cameras(media: Path) -> dict[int, Path]:
    video = media / "Video ISO Files"
    if not video.is_dir():
        return {}
    found = {}
    pattern = re.compile(r".* CAM (\d+) 01\.mp4$")
    for path in video.iterdir():
        match = pattern.match(path.name)
        if match:
            found[int(match.group(1))] = path
    return dict(sorted(found.items()))


def ensure_project(
    project: Path, media: Path, shoot: str, nile: Path, cams: dict[int, Path]
) -> None:
    project.parent.mkdir(parents=True, exist_ok=True)
    marker = project.parent / MARKER
    write_marker = lambda: marker.write_text(
        json.dumps({"media": str(media.resolve()), "shoot": shoot}),
        encoding="utf-8",
    )
    if project.is_file():
        groups = run([str(nile), "group", "ls", "-p", str(project)]).stdout
        expected = [
            cam
            for cam in cams
            if (media / "Audio Source Files" / f"{media.name} CAM {cam} 01.wav").is_file()
        ]
        if any(f"{shoot}/CAM {cam}" in groups for cam in expected):
            if marker.is_file():
                recorded = load(marker)
                if not isinstance(recorded, dict) or recorded.get("media") != str(
                    media.resolve()
                ):
                    fail(
                        f"{project} belongs to another media directory; "
                        "use a different COURSE_QA_DIR"
                    )
            else:
                write_marker()
            return
        fail(
            f"{project} has no {shoot}/CAM groups; rerun with --rebuild"
        )
    run([str(nile), "init", "-p", str(project), "--force"])
    # Mark the directory before importing, so a failed first run is still
    # recognisable to --rebuild.
    write_marker()
    audio = media / "Audio Source Files"
    imported = 0
    for cam, video in cams.items():
        wav = audio / f"{media.name} CAM {cam} 01.wav"
        if not wav.is_file():
            print(
                f"course-real-media: CAM {cam} has no wav; skipping group",
                file=sys.stderr,
            )
            continue
        run(
            [
                str(nile),
                "import",
                "-p",
                str(project),
                "--group",
                f"{shoot}/CAM {cam}",
                str(video),
                str(wav),
            ]
        )
        imported += 1
    if imported == 0:
        fail("no camera had a matching audio source; is this a shoot directory?")
    write_marker()


def safe_rebuild(qa: Path, media: Path) -> None:
    if not qa.exists():
        return
    if not qa.is_dir():
        fail(f"{qa} is not a directory; refusing to rebuild")
    resolved = qa.resolve()
    home = Path.home().resolve()
    media_resolved = media.resolve()
    if (
        resolved == home
        or resolved == Path("/")
        or resolved == media_resolved
        or resolved in media_resolved.parents
        or media_resolved in resolved.parents
    ):
        fail(
            f"refusing to remove {resolved}; set COURSE_QA_DIR to a dedicated directory"
        )
    marker = resolved / MARKER
    if not marker.is_file():
        fail(f"refusing to remove {resolved}: not a course QA project")
    try:
        recorded = json.loads(marker.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        fail(f"refusing to remove {resolved}: unreadable marker ({error})")
    if recorded.get("media") != str(media_resolved):
        fail(f"refusing to remove {resolved}: marker is for another media directory")
    if not (resolved / "nile.json").is_file() and not (resolved / ".nile").is_dir():
        fail(f"refusing to remove {resolved}: no nile state")
    shutil.rmtree(resolved)


def coverage(item: dict, shoot: str, start: float) -> dict:
    item = dict(item)
    item.update(
        {
            "status": "covered",
            "underlying": "covered",
            "spoken": True,
            "demo": True,
            "clarity": "clear",
            "flags": [],
            "reasons": [],
            "flubs": [],
            "signals": [],
            "hasTeach": True,
            "hasClearTeach": True,
            "delivery": {
                "needsRerecord": False,
                "clearFumbled": False,
                "unclearTeach": [],
                "flubs": [],
            },
            "hits": [
                {
                    "item": item["id"],
                    "shoot": shoot,
                    "start": start,
                    "end": start + 10.0,
                    "quote": "real-media visual check",
                    "confidence": 0.9,
                    "kind": "demo",
                    "clarity": "clear",
                    "note": "synthetic hit for the real-media visual check",
                }
            ],
        }
    )
    return {"shoots": {shoot: {}}, "items": {item["id"]: item}}


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--allow-skip", action="store_true")
    parser.add_argument("--rebuild", action="store_true")
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    media_env = os.environ.get("COURSE_MEDIA")
    qa_env = os.environ.get("COURSE_QA_DIR")
    if not media_env or not qa_env:
        skip("set COURSE_MEDIA and COURSE_QA_DIR for this project", args.allow_skip)
    media = Path(media_env).expanduser()
    shoot = os.environ.get("COURSE_SHOOT") or media.name
    qa = Path(qa_env).expanduser()
    item_id = os.environ.get("COURSE_ITEM", "skills.template")
    start = float(os.environ.get("COURSE_WINDOW", "50"))
    face_cam = os.environ.get("COURSE_FACE_CAM", "1")
    work_cams = os.environ.get("COURSE_WORK_CAMS", "2,3")
    min_face_share = float(os.environ.get("COURSE_MIN_FACE_SHARE", "0.5"))
    python_env = os.environ.get("COURSE_PYTHON")
    python = Path(python_env or "python3").expanduser()
    face_model_env = os.environ.get("COURSE_FACE_MODEL")
    face_model = Path(face_model_env).expanduser() if face_model_env else None
    script = root / "python" / "ml" / "visual_cv.py"

    if not media.is_dir() or not (media / "Video ISO Files").is_dir():
        skip(f"no shoot media at {media} (set COURSE_MEDIA)", args.allow_skip)
    cams = cameras(media)
    if not cams:
        skip(f"no CAM n 01.mp4 files under {media / 'Video ISO Files'}", args.allow_skip)
    if shutil.which("ffmpeg") is None:
        skip("ffmpeg is not on PATH", args.allow_skip)
    if not script.is_file():
        skip(f"missing {script}", args.allow_skip)
    if not (python.is_file() or shutil.which(str(python))):
        if python_env:
            fail(f"COURSE_PYTHON not found: {python}")
        skip("python3 is not on PATH", args.allow_skip)
    if face_model is not None and not face_model.is_file():
        fail(f"COURSE_FACE_MODEL not found: {face_model}")

    if not args.no_build:
        # Always build: a stale target/debug binary would exercise old code.
        run(
            ["cargo", "build", "-q", "-p", "nile", "-p", "course-expert"],
            cwd=root,
        )
    nile = binary(root, "NILE_BIN", "target/debug/nile")
    course = binary(root, "NILE_COURSE_BIN", "target/debug/course")
    project = qa / "nile.json"
    if args.rebuild:
        safe_rebuild(qa, media)
    ensure_project(project, media, shoot, nile, cams)
    print(f"course-real-media: {project}", file=sys.stderr)

    env = os.environ.copy()
    env["NILE_BIN"] = str(nile)
    inventory_path = qa / "inventory.json"
    inventory_path.write_text(
        run([str(course), "--project", str(project), "inventory"], env=env).stdout,
        encoding="utf-8",
    )
    inventory = load(inventory_path)
    if not inventory.get("shoots"):
        fail(f"{inventory_path} has no shoots")

    outline = json.loads(run([str(course), "outline"]).stdout)
    item = next((entry for entry in outline["items"] if entry["id"] == item_id), None)
    if item is None:
        fail(f"outline item {item_id!r} not found")
    coverage_path = qa / "coverage.json"
    coverage_path.write_text(
        json.dumps(coverage(item, shoot, start)), encoding="utf-8"
    )

    out = qa / "verify"
    command = [
        str(course),
        "verify",
        "--nile-project",
        str(project),
        "--inventory",
        str(inventory_path),
        "--coverage",
        str(coverage_path),
        "--out",
        str(out),
        "--nile",
        str(nile),
        "--python",
        str(python),
        "--script",
        str(script),
        "--max",
        "1",
        "--fps",
        "1/5",
        "--width",
        "320",
        "--height",
        "180",
        "--face-cam",
        face_cam,
        "--work-cams",
        work_cams,
        "--timeout",
        "180",
        "--force",
    ]
    if face_model is not None:
        command += ["--face-model", str(face_model)]
    result = json.loads(run(command).stdout)

    errors = result.get("errors") or []
    if errors:
        fail(f"verify errors: {errors}")
    entry = result.get("items", {}).get(item_id)
    if not isinstance(entry, dict):
        fail(f"verify result has no item {item_id}")
    visual = entry.get("visual")
    if not isinstance(visual, dict):
        fail(f"item {item_id} has no visual: {entry}")
    if visual.get("verdict") != "live":
        fail(f"item {item_id} is {visual.get('verdict')!r}, expected live")
    sheet = entry.get("sheet")
    if not sheet or not (out / sheet).is_file():
        fail(f"item {item_id} has no contact sheet under {out}")
    verify_entry = result.get("verify", {}).get(item_id, {})
    if verify_entry.get("frames", 0) <= 0:
        fail(f"item {item_id} sampled no frames")

    if face_model is not None or os.environ.get("COURSE_EXPECT_FACE") == "1":
        if visual.get("facesAvailable") is False:
            fail(f"face detector unavailable: {visual.get('notes')}")
        face_share = visual.get("faceShare")
        if (
            not isinstance(face_share, (int, float))
            or face_share < min_face_share
        ):
            fail(
                f"face share {face_share!r} below {min_face_share}: "
                f"{visual.get('notes')}"
            )
        print(
            f"course-real-media: live, face {visual.get('faceShare')}, "
            f"{verify_entry.get('frames')} frame(s)",
            file=sys.stderr,
        )
    else:
        print(
            f"course-real-media: live, {verify_entry.get('frames')} frame(s) "
            "(face check skipped: set COURSE_FACE_MODEL)",
            file=sys.stderr,
        )
    print("course-real-media: ok")


if __name__ == "__main__":
    main()
