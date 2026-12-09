"""Build and seed the clip-parity QA project."""

from __future__ import annotations

import json
import sys
from pathlib import Path

from .clip_common import MARKER, fail, group_names, load, rat, run

def ensure_project(
    qa: Path,
    media: Path,
    shoot: str,
    nile: Path,
    program: Path,
    cams: dict[int, tuple[Path, Path | None]],
) -> Path:
    project = qa / "nile.json"
    qa.mkdir(parents=True, exist_ok=True)
    marker = qa / MARKER
    write_marker = lambda: marker.write_text(
        json.dumps({"media": str(media.resolve()), "shoot": shoot}),
        encoding="utf-8",
    )
    if project.is_file():
        groups = group_names(run([str(nile), "group", "ls", "-p", str(project)]).stdout)
        expected = [
            f"{shoot}/CAM {number}"
            for number, (_, wav) in cams.items()
            if wav is not None
        ]
        if any(wav is not None for _, wav in cams.values()):
            expected.append(f"{shoot}/PRG")
        if expected and all(group in groups for group in expected):
            if marker.is_file():
                recorded = load(marker)
                if not isinstance(recorded, dict) or recorded.get("media") != str(
                    media.resolve()
                ):
                    fail(
                        f"{project} belongs to another media directory; "
                        "use a different CLIP_QA_DIR"
                    )
            else:
                write_marker()
            return project
        fail(f"{project} is missing expected CAM/PRG groups; rerun with --rebuild")

    run([str(nile), "init", "-p", str(project), "--force"])
    write_marker()
    run([str(nile), "add", "-p", str(project), "--at", "0", str(program)])
    for number, (video, wav) in cams.items():
        if wav is None:
            print(
                f"clip-parity: CAM {number} has no wav; skipping group",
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
                f"{shoot}/CAM {number}",
                str(video),
                str(wav),
            ]
        )
    # Put the programme in a group too, so the angle planner can use it as
    # one of the pooled cameras; the mic is only the two-file partner.
    mic = next((wav for _, wav in cams.values() if wav is not None), None)
    if mic is not None:
        run(
            [
                str(nile),
                "import",
                "-p",
                str(project),
                "--group",
                f"{shoot}/PRG",
                str(program),
                str(mic),
            ]
        )
    return project


def selection_fixture(
    reference: dict,
    asset: int,
    asset_name: str,
    transcript_hash: str,
) -> dict:
    def clip(entry: dict) -> dict:
        moments = []
        for moment in entry.get("moments") or []:
            moments.append(
                {
                    "start": rat(moment["start"]),
                    "end": rat(moment["end"]),
                    "quote": moment.get("quote", ""),
                }
            )
        return {
            "id": entry["id"],
            "start": rat(entry["start"]),
            "end": rat(entry["end"]),
            "quote": entry.get("quote", ""),
            "reason": entry.get("reason", ""),
            "moments": moments,
            "score": float(entry.get("score", 1.0)),
            "approved": False,
        }

    constraints = reference.get("constraints") or {}
    return {
        "schema": "clip.selection/3",
        "prompt": reference.get("prompt", ""),
        "prompt_hash": reference.get("prompt_hash", ""),
        "asset": asset,
        "asset_name": asset_name,
        "transcript_hash": transcript_hash,
        "models": reference.get("models")
        or {"miner": "reference", "reviewer": "off"},
        "constraints": {
            "max_clips": int(constraints.get("maxClips", 5)),
            "min_dur": rat(float(constraints.get("minDur", 45))),
            "max_dur": rat(float(constraints.get("maxDur", 60))),
            "pad": rat(float(constraints.get("pad", 1.5))),
            "composite": bool(constraints.get("composite", True)),
        },
        "chunks": 0,
        "failed_chunks": [],
        "clips": [clip(entry) for entry in reference.get("clips", [])],
    }
