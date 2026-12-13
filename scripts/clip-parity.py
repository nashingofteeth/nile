#!/usr/bin/env python3
"""Optional clip selection/candidate parity for a show project.

Builds a nile project from one shoot directory, seeds the reference
transcript, converts clipgen's reference `selection.json` to the Rust
selection schema, runs `clipgen plan --selection … --angles`, and compares
the chosen candidate and source scope with the reference clip's
`approved_window` / `meta.json`. The candidate window and source scope are
asserted. Camera spans and crop windows are compared against the reference
clip's applied `segments`: camera-time overlap and crop-centre differences are
reported. Structural checks (at least two contiguous in-window angle spans
matching the source ranges) are asserted: the Rust planner is the deterministic
first slice (alternate by asset id), while the reference uses clipgen's visual
judge.

    CLIP_MEDIA=$SHOW CLIP_QA_DIR=$QA CLIP_REQUIRED_CLIP=clip_01 \
      scripts/clip-parity.py
    CLIP_QA_DIR=$QA scripts/clip-parity.py --rebuild

Environment:
  CLIP_MEDIA      show directory (required)
  CLIP_QA_DIR     QA project/cache directory (required)
  CLIP_SHOOT      group prefix (default: the media directory name)
  CLIP_PROGRAM    programme mp4 (default the show's top-level `*.mp4`)
  CLIP_TRANSCRIPT transcript JSONL (default <media>/.clipgen/transcript.jsonl)
  CLIP_SELECTION  reference selection (default <media>/.clipgen/selection.json)
  CLIP_REQUIRED_CLIP  clip id the reference selection must contain (required)
  CLIP_MANIFEST   clip expert manifest (default experts/clip/expert.json)
  CLIP_FPS        frame rate for the snap tolerance (default 24)
  NILE_BIN        nile binary (default target/debug/nile; overrides used as-is)
  CLIPGEN_BIN     clipgen binary (default target/debug/clipgen; overrides used as-is)

Missing show media/selection/transcript exits 2; `--allow-skip` exits 0.
`--rebuild` recreates the QA project after a home/media/marker safety check.
`--no-build` reuses `target/debug` as-is.
"""
from __future__ import annotations

import argparse
import json
import math
import os
import re
import shutil
import subprocess
import sys
from fractions import Fraction
from pathlib import Path


from parity.clip_common import (
    binary,
    camera_files,
    fail,
    load,
    program_file,
    run,
    safe_rebuild,
    skip,
)
from parity.clip_compare import compare, meta_from_plan, selection_meta
from parity.clip_project import ensure_project, selection_fixture

def check_frame_rows(path: Path) -> None:
    """The planner reads these rows; luma3 must be present (vivid/subject are
    optional for a blank/face-less shot, but their keys are reported)."""
    data = load(path)
    rows = data.get("frames") if isinstance(data, dict) else data
    if not rows:
        fail(f"{path}: no frame rows")
    keys = sorted(
        {key for row in rows for key in ("luma3", "vivid", "subject") if key in row}
    )
    if "luma3" not in keys:
        fail(f"{path}: rows lack luma3 (keys: {keys})")
    print(f"clip-parity: frame rows {keys}", file=sys.stderr)


def main() -> None:
    parser = argparse.ArgumentParser()
    parser.add_argument("--allow-skip", action="store_true")
    parser.add_argument("--rebuild", action="store_true")
    parser.add_argument("--no-build", action="store_true")
    parser.add_argument("--judge-sheet", action="append", default=[])
    parser.add_argument("--judge-cams")
    parser.add_argument("--crop-motion", action="store_true")
    parser.add_argument("--frames")
    parser.add_argument("--directives")
    parser.add_argument("--fixture")
    parser.add_argument("--turns")
    parser.add_argument("--judge-samples", type=int)
    parser.add_argument("--judge-model")
    parser.add_argument("--crop-target")
    parser.add_argument("--overhead-split", action="store_true")
    parser.add_argument("--material-view", action="store_true")
    parser.add_argument("--camera-decisions")
    parser.add_argument("--dump-plan")
    parser.add_argument("--reference-plan")
    parser.add_argument("--compare-plan")
    args = parser.parse_args()

    root = Path(__file__).resolve().parent.parent
    media_env = os.environ.get("CLIP_MEDIA")
    qa_env = os.environ.get("CLIP_QA_DIR")
    required_clip = os.environ.get("CLIP_REQUIRED_CLIP")
    if not media_env or not qa_env or not required_clip:
        skip(
            "set CLIP_MEDIA, CLIP_QA_DIR and CLIP_REQUIRED_CLIP for this project",
            args.allow_skip,
        )
    media = Path(media_env).expanduser()
    qa = Path(qa_env).expanduser()
    shoot = os.environ.get("CLIP_SHOOT") or media.name
    try:
        fps = float(os.environ.get("CLIP_FPS", "24"))
    except ValueError:
        fail("CLIP_FPS expects a number")
    if not math.isfinite(fps) or fps <= 0:
        fail("CLIP_FPS expects a positive finite number")
    manifest = Path(
        os.environ.get("CLIP_MANIFEST", root / "experts" / "clip" / "expert.json")
    ).expanduser()
    transcript = Path(
        os.environ.get("CLIP_TRANSCRIPT", media / ".clipgen" / "transcript.jsonl")
    ).expanduser()
    selection_path = Path(
        os.environ.get("CLIP_SELECTION", media / ".clipgen" / "selection.json")
    ).expanduser()

    if not media.is_dir():
        skip(f"no show media at {media} (set CLIP_MEDIA)", args.allow_skip)
    program = program_file(media)
    if program is None or not program.is_file():
        skip(f"no programme mp4 under {media}", args.allow_skip)
    cams = camera_files(media)
    if not cams:
        skip(f"no CAM n 01.mp4 files under {media / 'Video ISO Files'}", args.allow_skip)
    if not transcript.is_file():
        skip(f"no transcript at {transcript}", args.allow_skip)
    if not selection_path.is_file():
        skip(f"no reference selection at {selection_path}", args.allow_skip)
    if not manifest.is_file():
        skip(f"no clip manifest at {manifest}", args.allow_skip)
    if shutil.which("ffprobe") is None:
        skip("ffprobe is not on PATH", args.allow_skip)

    if not args.no_build:
        run(
            ["cargo", "build", "-q", "-p", "nile", "-p", "clip-expert"],
            cwd=root,
        )
    nile = binary(root, "NILE_BIN", "target/debug/nile")
    clipgen = binary(root, "CLIPGEN_BIN", "target/debug/clipgen")

    if args.rebuild:
        safe_rebuild(qa, media)
    project = ensure_project(qa, media, shoot, nile, program, cams)
    print(f"clip-parity: {project}", file=sys.stderr)

    seed = json.loads(
        run(
            [
                str(clipgen),
                "seed",
                "--project",
                str(qa),
                "--manifest",
                str(manifest),
                "--jsonl",
                str(transcript),
                "--asset",
                program.name,
            ]
        ).stdout
    )
    asset = int(seed["asset"])
    transcript_hash = seed["hash"]

    reference = load(selection_path)
    clips = reference.get("clips") or []
    if not any(clip.get("id") == required_clip for clip in clips):
        fail(f"reference selection is missing {required_clip}")
    selected = next(
        (
            clip
            for clip in clips
            if clip.get("id") == required_clip
            and len(clip.get("moments") or []) <= 1
        ),
        None,
    )
    if selected is None:
        selected = next(
            (clip for clip in clips if len(clip.get("moments") or []) <= 1),
            None,
        )
    if selected is None:
        fail("reference selection has no single-span clip")
    clip_id = selected.get("id")
    meta_path = media / "clips" / clip_id / "meta.json"
    if meta_path.is_file():
        meta = load(meta_path)
    else:
        # A selection-only reference (no assembled clip) still carries the
        # edit plan/crop windows; compare against those.
        meta = selection_meta(selected)
        print(
            f"clip-parity: no {meta_path}; using the selection's edit_plan",
            file=sys.stderr,
        )
    if args.reference_plan:
        meta = meta_from_plan(
            json.loads(Path(args.reference_plan).expanduser().read_text(encoding="utf-8"))
        )
    approved = meta.get("approved_window") or {}
    # Both are reference artifacts; a millisecond of drift is a real mismatch.
    for field in ("start", "end"):
        if abs(float(selected[field]) - float(approved[field])) > 1e-6:
            fail(
                f"reference selection {clip_id} {field} {selected[field]} != "
                f"meta approved_window {approved[field]}"
            )
    fixture = selection_fixture(reference, asset, program.name, transcript_hash)
    # Plan the required reference clip, not whichever clip happens to be first.
    fixture["clips"] = [clip for clip in fixture["clips"] if clip["id"] == clip_id]
    selections = qa / "experts" / "clip" / "selections"
    selections.mkdir(parents=True, exist_ok=True)
    (selections / "reference.json").write_text(
        json.dumps(fixture, indent=1), encoding="utf-8"
    )

    plan_args = [
        str(clipgen),
        "plan",
        "--project",
        str(qa),
        "--manifest",
        str(manifest),
        "--selection",
        "selections/reference.json",
        "--angles",
    ]
    for sheet in args.judge_sheet:
        plan_args.extend(["--judge-sheet", str(Path(sheet).expanduser())])
    if args.judge_cams:
        plan_args.extend(["--judge-cams", args.judge_cams])
    if args.judge_samples:
        plan_args.extend(["--judge-samples", str(args.judge_samples)])
    if args.judge_model:
        plan_args.extend(["--judge-model", args.judge_model])
    if args.crop_target:
        plan_args.extend(["--crop-target", args.crop_target])
    if args.overhead_split:
        plan_args.append("--overhead-split")
    if args.material_view:
        plan_args.append("--material-view")
    if args.camera_decisions:
        plan_args.extend(
            ["--camera-decisions", str(Path(args.camera_decisions).expanduser())]
        )
    if args.crop_motion:
        plan_args.append("--crop-motion")
    if args.frames:
        frame_path = Path(args.frames).expanduser()
        check_frame_rows(frame_path)
        plan_args.extend(["--frames", str(frame_path)])
    if args.directives:
        plan_args.extend(["--directives", str(Path(args.directives).expanduser())])
    if args.fixture:
        plan_args.extend(["--angle-fixture", str(Path(args.fixture).expanduser())])
    if args.turns:
        plan_args.extend(["--turns", str(Path(args.turns).expanduser())])
    if args.compare_plan:
        plan = json.loads(
            Path(args.compare_plan).expanduser().read_text(encoding="utf-8")
        )
    else:
        plan = json.loads(run(plan_args).stdout)
    if args.dump_plan:
        Path(args.dump_plan).expanduser().write_text(
            json.dumps(plan, indent=1), encoding="utf-8"
        )
    # `plan` prints a dual-aspect pair; the reference comparison is the
    # 9:16 (portrait) plan, which carries the candidate and source scope.
    if "candidate" not in plan:
        plan = plan.get("portrait") or plan.get("landscape") or plan
    notes = compare(plan, meta, program.name, fps)
    for note in notes:
        print(f"clip-parity: {note}", file=sys.stderr)
    print(
        f"clip-parity: candidate {clip_id} {plan['candidate']['start']}–"
        f"{plan['candidate']['end']} matches"
    )
    print("clip-parity: ok")


if __name__ == "__main__":
    main()
