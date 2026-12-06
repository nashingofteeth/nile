#!/usr/bin/env python3
"""Optional speaker/mar real-media check on the Carnation show.

Exercises the whole speaker path on the reference's already-extracted clip
frames: convert each camera's JPGs to PPM with a `nile frames`-shaped
manifest, run nile's sidecar for `mar`, feed the rows to `clipgen speakers`
with the show's diarization turns, and compare the map with the reference
`.clipgen/speakers.json`. `clipgen subjects` runs on the same rows for seats
and work. Nothing here is a gate; it proves the port on real footage.

    scripts/clip-speaker-media.py
    scripts/clip-speaker-media.py --no-build
    CLIP_MEDIA=~/261130_Berry_Table_Arrangement CLIP_CLIP=clip_01 \
      scripts/clip-speaker-media.py --allow-skip

Environment:
  CLIP_MEDIA           show directory (default ~/261014_Carnation)
  CLIP_CLIP            reference clip id (default clip_01)
  CLIP_FPS             reference extraction rate (default 4)
  CLIP_STRIDE          keep every Nth frame per camera (default 4)
  CLIP_FACE_CAM        face camera (default 1)
  CLIP_HANDS           hands cameras (default 2,3)
  CLIP_TURNS           diarization JSONL (default <media>/.clipgen/diarization.jsonl)
  CLIP_FRAMES          clip frames (default <media>/.clipgen/frames/<clip>)
  CLIP_REFERENCE_MAP   whole-show reference map (default <media>/.clipgen/speakers.json)
  CLIPGEN_LIB          clipgen crop.js for same-window parity
                       (default ~/clip-generator/clipgen/lib/crop.js; node is
                       required for that check, otherwise it is skipped)
  --no-build           do not rebuild clipgen before running
  CLIP_FACE_MODEL      YuNet ONNX model (default the clipgen sidecar models)
  CLIP_LANDMARK_MODEL  68-landmark ONNX model (default beside the face model)
  CLIP_PYTHON          Python with cv2/onnxruntime (default ~/clip-generator/.venv/bin/python)
  CLIPGEN_BIN          clipgen binary (default target/debug/clipgen)

Missing media/models/Python exits 2; `--allow-skip` exits 0.
"""
from __future__ import annotations

import argparse
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

FRAME = re.compile(r"cam(\d+)_r(-?\d+)_(\d+)\.jpg$")


def fail(message: str) -> None:
    raise SystemExit(f"clip-speaker-media: {message}")


def skip(message: str, allow_skip: bool) -> None:
    print(f"clip-speaker-media: {message}", file=sys.stderr)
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


def input_path(
    env: str, default: Path | str, kind: str, allow_skip: bool, label: str
) -> tuple[Path, bool]:
    """An env path: explicit missing fails, default missing skips."""
    raw = os.environ.get(env)
    path = Path(raw if raw is not None else default).expanduser()
    exists = path.is_dir() if kind == "dir" else path.is_file()
    if exists:
        return path, raw is not None
    if raw is not None:
        fail(f"{env} not found: {path}")
    skip(f"no {label} at {path}", allow_skip)
    return path, False


def read_turns(path: Path) -> list[dict]:
    """Turns as a JSON array or JSONL, the same shapes `clipgen` accepts."""
    text = path.read_text(encoding="utf-8")
    if text.lstrip().startswith("["):
        return json.loads(text)
    return [json.loads(line) for line in text.splitlines() if line.strip()]


def selected_frames(frames: Path, fps: float, stride: int) -> list[dict]:
    """Every Nth reference frame, with its wall-clock source time."""
    rows = []
    by_cam: dict[int, list[tuple[int, int, Path]]] = {}
    for path in frames.iterdir():
        match = FRAME.match(path.name)
        if not match:
            continue
        cam, start, index = (int(part) for part in match.groups())
        by_cam.setdefault(cam, []).append((start, index, path))
    for cam, entries in sorted(by_cam.items()):
        entries.sort(key=lambda entry: (entry[0], entry[1]))
        for start, index, path in entries[::stride]:
            t = start / 10 + (index - 1) / fps
            rows.append({"cam": cam, "t": t, "path": path})
    return rows


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--allow-skip", action="store_true")
    parser.add_argument("--no-build", action="store_true")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    clip = os.environ.get("CLIP_CLIP", "clip_01")
    try:
        fps = float(os.environ.get("CLIP_FPS", "4"))
        stride = int(os.environ.get("CLIP_STRIDE", "4"))
    except ValueError:
        fail("CLIP_FPS/CLIP_STRIDE expect numbers")
    if fps <= 0 or stride <= 0:
        fail("CLIP_FPS/CLIP_STRIDE expect positive values")
    face_cam = os.environ.get("CLIP_FACE_CAM", "1")
    hands = os.environ.get("CLIP_HANDS", "2,3")
    media, _ = input_path("CLIP_MEDIA", "~/261014_Carnation", "dir", args.allow_skip, "show media")
    frames, _ = input_path(
        "CLIP_FRAMES", media / ".clipgen" / "frames" / clip, "dir", args.allow_skip, "clip frames"
    )
    turns, _ = input_path(
        "CLIP_TURNS", media / ".clipgen" / "diarization.jsonl", "file", args.allow_skip, "diarization"
    )
    reference_map = Path(
        os.environ.get("CLIP_REFERENCE_MAP", media / ".clipgen" / "speakers.json")
    ).expanduser()
    if os.environ.get("CLIP_REFERENCE_MAP") is not None and not reference_map.is_file():
        fail(f"CLIP_REFERENCE_MAP not found: {reference_map}")
    models, _ = input_path(
        "CLIP_FACE_MODEL",
        "~/clip-generator/sidecars/models/face_detection_yunet_2023mar.onnx",
        "file",
        args.allow_skip,
        "face model",
    )
    landmark, _ = input_path(
        "CLIP_LANDMARK_MODEL",
        models.parent / "face_landmarker_68.onnx",
        "file",
        args.allow_skip,
        "landmark model",
    )
    python_raw = os.environ.get("CLIP_PYTHON")
    if python_raw is not None:
        python = Path(python_raw).expanduser()
        if not python.is_file():
            fail(f"CLIP_PYTHON not found: {python}")
        explicit_python = True
    else:
        venv = Path("~/clip-generator/.venv/bin/python").expanduser()
        python = venv if venv.is_file() else Path(shutil.which("python3") or "python3")
        explicit_python = False
    if shutil.which(str(python)) is None:
        skip(f"no Python at {python}", args.allow_skip)
    clipgen_lib = Path(
        os.environ.get("CLIPGEN_LIB", "~/clip-generator/clipgen/lib/crop.js")
    ).expanduser()
    if os.environ.get("CLIPGEN_LIB") is not None and not clipgen_lib.is_file():
        fail(f"CLIPGEN_LIB not found: {clipgen_lib}")
    sidecar = root / "python" / "ml" / "visual_cv.py"
    clipgen_override = os.environ.get("CLIPGEN_BIN")
    clipgen = Path(
        clipgen_override
        if clipgen_override is not None
        else root / "target" / "debug" / "clipgen"
    ).expanduser()
    if clipgen_override is not None and not clipgen.is_file():
        fail(f"CLIPGEN_BIN not found: {clipgen}")
    if shutil.which("ffmpeg") is None:
        skip("ffmpeg is not on PATH", args.allow_skip)
    probe = subprocess.run(
        [str(python), "-c", "import cv2, onnxruntime"],
        capture_output=True,
        text=True,
    )
    if probe.returncode != 0:
        detail = (probe.stderr.strip().splitlines() or ["unknown error"])[-1]
        if explicit_python:
            fail(f"CLIP_PYTHON lacks cv2/onnxruntime: {detail}")
        skip(f"{python} lacks cv2/onnxruntime (set CLIP_PYTHON): {detail}", args.allow_skip)
    if not args.no_build and clipgen_override is None:
        run(["cargo", "build", "-q", "-p", "clip-expert"], cwd=root)
    if not clipgen.is_file():
        skip(f"no clipgen at {clipgen} (cargo build -p clip-expert)", args.allow_skip)

    rows = selected_frames(frames, fps, stride)
    if not rows:
        skip(f"no reference frames under {frames}", args.allow_skip)

    work = Path(tempfile.mkdtemp(prefix="clip-speaker-media-"))
    try:
        ppm_dir = work / "ppm"
        ppm_dir.mkdir()
        manifest = []
        for row in rows:
            name = row["path"].stem + ".ppm"
            run(
                [
                    "ffmpeg",
                    "-nostdin",
                    "-v",
                    "error",
                    "-y",
                    "-i",
                    str(row["path"]),
                    "-pix_fmt",
                    "rgb24",
                    str(ppm_dir / name),
                ]
            )
            manifest.append({"file": name, "time": f"{row['t']:.6f}"})
        (ppm_dir / "manifest.json").write_text(
            json.dumps({"frames": manifest}), encoding="utf-8"
        )

        cv = json.loads(
            run(
                [
                    str(python),
                    str(sidecar),
                    "--frames-dir",
                    str(ppm_dir),
                    "--faces",
                    "--face-model",
                    str(models),
                    "--landmark-model",
                    str(landmark),
                    "--out",
                    "-",
                ]
            ).stdout
        )
        if not cv.get("mouthAvailable"):
            fail("the sidecar did not report mouthAvailable")
        with_mar = sum(
            1
            for frame in cv.get("frames", [])
            for face in frame.get("faces", [])
            if face.get("mar") is not None
        )
        if with_mar == 0:
            fail("no sampled face carried a mouth-aspect ratio")
        if any("t" not in frame for frame in cv.get("frames", [])):
            fail("manifest times did not reach the sidecar rows")

        frames_json = work / "frames.json"
        frames_json.write_text(json.dumps(cv), encoding="utf-8")
        speakers = json.loads(
            run(
                [
                    str(clipgen),
                    "speakers",
                    "--frames",
                    str(frames_json),
                    "--turns",
                    str(turns),
                ]
            ).stdout
        )
        side_map = speakers.get("side_map") or {}
        if not any(side in ("left", "right") for side in side_map.values()):
            fail(f"speaker map has no seat: {speakers}")

        print(f"  speakers: {json.dumps(side_map, sort_keys=True)} "
              f"conf {speakers.get('confidence')} ({speakers.get('basis')})")
        matched = 0
        if reference_map.is_file():
            reference = (load(reference_map) or {}).get("sideMap") or {}
            print(f"  whole-show reference: {json.dumps(reference, sort_keys=True)}")
            for speaker, side in side_map.items():
                if reference.get(speaker) in ("left", "right") and side in (
                    "left",
                    "right",
                ):
                    matched += reference[speaker] == side
            if reference and matched == 0:
                print(
                    "  note: this window disagrees with the whole-show map "
                    "(clip-local activity; the same-window reference check follows)"
                )
        else:
            print(f"  note: no whole-show map at {reference_map}")
        if clipgen_lib.is_file() and shutil.which("node") is not None:
            turns_json = work / "turns.json"
            turns_json.write_text(json.dumps(read_turns(turns)), encoding="utf-8")
            script = (
                "import fs from 'node:fs';"
                "import { speakerSideMap } from "
                + json.dumps(str(clipgen_lib))
                + ";"
                "const frames = JSON.parse(fs.readFileSync(process.argv[1], 'utf8'));"
                "const turns = JSON.parse(fs.readFileSync(process.argv[2], 'utf8'));"
                "const by = {};"
                "for (const f of frames.frames) (by[f.cam] ??= []).push({t: f.t, faces: f.faces});"
                "console.log(JSON.stringify(speakerSideMap(turns, by)));"
            )
            reference = json.loads(
                run(
                    [
                        "node",
                        "--input-type=module",
                        "-e",
                        script,
                        str(frames_json),
                        str(turns_json),
                    ]
                ).stdout
            )
            if speakers.get("side_map") != reference.get("map"):
                fail(
                    "same-window map differs from clipgen: "
                    f"{speakers.get('side_map')} != {reference.get('map')}"
                )
            if abs(
                float(speakers.get("confidence") or 0)
                - float(reference.get("confidence") or 0)
            ) > 1e-9:
                fail(
                    "same-window confidence differs from clipgen: "
                    f"{speakers.get('confidence')} != {reference.get('confidence')}"
                )
            print("  same-window clipgen parity: map and confidence agree")
        else:
            print(
                "  note: same-window parity skipped "
                "(set CLIPGEN_LIB and install node)"
            )

        subjects = json.loads(
            run(
                [
                    str(clipgen),
                    "subjects",
                    "--frames",
                    str(frames_json),
                    "--face-cam",
                    face_cam,
                    "--hands",
                    hands,
                ]
            ).stdout
        )
        if not subjects.get("seats"):
            fail("no show seats were derived from the sampled frames")
        if not subjects.get("work"):
            print(
                "  note: no vivid work rows "
                "(the course sidecar does not emit vivid)"
            )

        print(f"clip-speaker-media: {clip} · {len(rows)} frame(s), {with_mar} face(s) with MAR")
        print(f"  whole-show sides matched: {matched}")
        print(f"  seats: {json.dumps(subjects.get('seats'), sort_keys=True)}")
        print(f"  work cams: {sorted(subjects.get('work', {}))}")
    finally:
        shutil.rmtree(work, ignore_errors=True)


if __name__ == "__main__":
    main()
