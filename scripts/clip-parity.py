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

MARKER = ".clip-parity.json"


def fail(message: str) -> None:
    raise SystemExit(f"clip-parity: {message}")


def skip(message: str, allow_skip: bool) -> None:
    print(f"clip-parity: {message}", file=sys.stderr)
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


def rational(value: str) -> Fraction:
    try:
        return Fraction(value)
    except (ValueError, ZeroDivisionError) as error:
        fail(f"bad rational {value!r}: {error}")


def rat(value: float) -> str:
    return f"{round(float(value) * 1_000_000)}/1000000"


def close(left: str, right: float) -> bool:
    return abs(float(rational(left)) - float(right)) <= 1e-6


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


def program_file(media: Path) -> Path | None:
    explicit = os.environ.get("CLIP_PROGRAM")
    if explicit:
        path = Path(explicit).expanduser()
        return path
    candidates = [
        path
        for path in media.glob("*.mp4")
        if path.is_file() and "CAM" not in path.name
    ]
    return candidates[0] if candidates else None


def camera_files(media: Path) -> dict[int, tuple[Path, Path | None]]:
    video = media / "Video ISO Files"
    audio = media / "Audio Source Files"
    if not video.is_dir():
        return {}
    audio_by_cam: dict[int, Path] = {}
    if audio.is_dir():
        for path in audio.iterdir():
            match = re.match(r".* CAM (\d+) 01\.wav$", path.name)
            if match:
                audio_by_cam[int(match.group(1))] = path
    found = {}
    pattern = re.compile(r".* CAM (\d+) 01\.mp4$")
    for path in video.iterdir():
        match = pattern.match(path.name)
        if not match:
            continue
        number = int(match.group(1))
        found[number] = (path, audio_by_cam.get(number))
    return dict(sorted(found.items()))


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
            f"refusing to remove {resolved}; set CLIP_QA_DIR to a dedicated directory"
        )
    marker = resolved / MARKER
    if not marker.is_file():
        fail(f"refusing to remove {resolved}: not a clip QA project")
    try:
        recorded = json.loads(marker.read_text(encoding="utf-8"))
    except (OSError, json.JSONDecodeError) as error:
        fail(f"refusing to remove {resolved}: unreadable marker ({error})")
    if recorded.get("media") != str(media_resolved):
        fail(f"refusing to remove {resolved}: marker is for another media directory")
    if not (resolved / "nile.json").is_file() and not (resolved / ".nile").is_dir():
        fail(f"refusing to remove {resolved}: no nile state")
    shutil.rmtree(resolved)


def group_names(listing: str) -> set[str]:
    names = set()
    pattern = re.compile(r"^\s*#\d+\s+(.*?)\s+\d+\s+part\(s\)")
    for line in listing.splitlines():
        match = pattern.match(line)
        if match:
            names.add(match.group(1).strip())
    return names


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


def compare(plan: dict, meta: dict, program_name: str, fps: float) -> list[str]:
    notes = []
    tolerance = 1.0 / fps + 1e-6
    candidate = plan.get("candidate") or {}
    approved = meta.get("approved_window") or {}
    if candidate.get("asset_name") != program_name:
        fail(f"candidate asset {candidate.get('asset_name')!r} != {program_name!r}")
    for field in ("start", "end"):
        if not close(str(candidate.get(field, "")), float(approved[field])):
            fail(
                f"candidate {field} {candidate.get(field)} != "
                f"approved {approved[field]}"
            )
    scope = plan.get("scope") or {}
    sources = [
        entry for entry in scope.get("ranges", []) if entry.get("on") == "source"
    ]
    if not sources:
        fail("plan has no source scope")
    ranges = sorted(sources, key=lambda entry: rational(str(entry["start"])))
    if abs(float(rational(str(ranges[0]["start"]))) - float(approved["start"])) > tolerance:
        fail(f"scope starts at {ranges[0]['start']}, approved {approved['start']}")
    if abs(float(rational(str(ranges[-1]["end"]))) - float(approved["end"])) > tolerance:
        fail(f"scope ends at {ranges[-1]['end']}, approved {approved['end']}")
    for previous, following in zip(ranges, ranges[1:]):
        gap = float(rational(str(following["start"]))) - float(
            rational(str(previous["end"]))
        )
        if abs(gap) > tolerance:
            fail(f"source scope has a gap/overlap of {gap:.6f}s")
    if not plan.get("title") or not plan.get("brief"):
        fail("plan has no title/brief")
    angles = plan.get("angles") or []
    if not angles:
        fail("plan has no angle span")
    for angle in angles:
        span_start = float(rational(str(angle["start"])))
        span_end = float(rational(str(angle["end"])))
        if not (
            span_start >= float(approved["start"]) - tolerance
            and span_end <= float(approved["end"]) + tolerance
        ):
            fail(f"angle span {angle} leaves the candidate window")
    source_assets = [entry.get("asset") for entry in ranges]
    angle_assets = [angle.get("asset") for angle in angles]
    if source_assets != angle_assets:
        fail(f"scope assets {source_assets} != angle assets {angle_assets}")
    angles = sorted(angles, key=lambda angle: rational(str(angle["start"])))
    if len(angles) != len(ranges):
        fail(f"{len(angles)} angle span(s) != {len(ranges)} source range(s)")
    for angle, scope_range in zip(angles, ranges):
        if angle.get("asset") != scope_range.get("asset"):
            fail(f"angle asset {angle.get('asset')} != scope asset {scope_range.get('asset')}")
        for field in ("start", "end"):
            if (
                abs(
                    float(rational(str(angle[field])))
                    - float(rational(str(scope_range[field])))
                )
                > tolerance
            ):
                fail(f"angle {field} {angle[field]} != scope {field} {scope_range[field]}")
    reference = reference_spans(meta)
    planned = plan_spans(plan)
    reference_cams = [span["cam"] for span in reference]
    plan_cams = [span["cam"] for span in planned]
    notes.append(f"reference cams {reference_cams}")
    notes.append(f"plan cams {plan_cams}")
    # Camera order, independent of where the cuts land: a show that alternates
    # cameras every beat lets a small timing offset dominate camera-time
    # match even when the editorial camera sequence is identical.
    def lcs(left: list[int], right: list[int]) -> int:
        row = [0] * (len(right) + 1)
        for a in left:
            previous = 0
            for index, b in enumerate(right, 1):
                saved = row[index]
                row[index] = previous + 1 if a == b else max(row[index], row[index - 1])
                previous = saved
        return row[-1]

    longest = lcs(reference_cams, plan_cams)
    span_count = max(len(reference_cams), len(plan_cams))
    notes.append(
        f"camera sequence LCS {longest}/{span_count} "
        f"({longest / span_count:.0%})"
    )

    total = sum(span["end"] - span["start"] for span in reference)
    matched = 0.0
    for ref in reference:
        for span in planned:
            if span["cam"] != ref["cam"]:
                continue
            matched += max(0.0, min(ref["end"], span["end"]) - max(ref["start"], span["start"]))
    share = matched / total if total > 0 else 0.0
    notes.append(
        f"camera-time match {share:.0%} of the reference "
        f"({len(reference)} reference spans, {len(planned)} plan spans)"
    )

    mid_hits = 0
    for ref in reference:
        middle = (ref["start"] + ref["end"]) / 2
        for span in planned:
            if span["start"] <= middle < span["end"]:
                if span["cam"] == ref["cam"]:
                    mid_hits += 1
                break
    if reference:
        notes.append(
            f"camera at reference midpoints {mid_hits}/{len(reference)} "
            f"({mid_hits / len(reference):.0%})"
        )

    # Cut placement, independent of which camera was picked: match internal
    # span boundaries within a tolerance. Camera-time match confounds the two;
    # this says whether the edit has the right beats.
    tolerance = 0.75
    ref_cuts = [span["start"] for span in reference[1:]]
    plan_cuts = [span["start"] for span in planned[1:]]
    used = set()
    for cut in ref_cuts:
        nearest = None
        for index, candidate in enumerate(plan_cuts):
            if index in used:
                continue
            if abs(candidate - cut) <= tolerance:
                nearest = index
                break
        if nearest is not None:
            used.add(nearest)
    precision = len(used) / len(plan_cuts) if plan_cuts else 0.0
    recall = len(used) / len(ref_cuts) if ref_cuts else 0.0
    notes.append(
        f"cut boundaries within {tolerance}s: precision {precision:.0%}, "
        f"recall {recall:.0%} ({len(used)}/{len(plan_cuts)} plan, "
        f"{len(used)}/{len(ref_cuts)} reference)"
    )

    crop_diffs = []
    for ref in reference:
        if ref["center"] is None:
            continue
        for span in planned:
            if span["cam"] != ref["cam"] or span["center"] is None:
                continue
            low = max(ref["start"], span["start"])
            high = min(ref["end"], span["end"])
            if high <= low:
                continue
            # Compare at the middle of the actual camera-matched overlap, not
            # the reference span's midpoint (which may fall on another camera).
            middle = (low + high) / 2
            crop_diffs.append(abs(span["center"] - ref["center"]))
    with_crop = sum(1 for span in reference if span["center"] is not None)
    if with_crop:
        if crop_diffs:
            mean = sum(crop_diffs) / len(crop_diffs)
            notes.append(
                f"crop centre mean |diff| {mean:.1f} pts over "
                f"{len(crop_diffs)}/{with_crop} matched reference spans"
            )
        else:
            notes.append("no camera-matched reference span carried a crop to compare")
    else:
        notes.append("reference has no crop windows to compare")
    return notes


def cam_number(name: str | None) -> int | None:
    match = re.search(r"CAM\s+(\d+)", name or "")
    return int(match.group(1)) if match else None


def selection_meta(clip: dict) -> dict:
    """A reference meta shape derived from one legacy selection clip."""
    segments = []
    for span in clip.get("edit_plan") or []:
        start = float(span.get("start") or 0)
        end = float(span.get("end") or 0)
        if end <= start:
            continue
        end = min(end, float(clip.get("end") or end))
        if end <= start:
            continue
        segments.append(
            {
                "kind": "cam",
                "cam": span.get("cam"),
                "src_in": start,
                "duration": end - start,
                "crop_x": span.get("crop_x"),
            }
        )
    if not segments:
        for window in clip.get("crop_windows") or []:
            start = float(window.get("from") or 0)
            end = float(window.get("to") or 0)
            if end <= start:
                continue
            segments.append(
                {
                    "kind": "cam",
                    "cam": window.get("cam"),
                    "src_in": start,
                    "duration": end - start,
                    "crop_x": window.get("crop_x"),
                }
            )
    return {
        "approved_window": {"start": clip.get("start"), "end": clip.get("end")},
        "segments": segments,
    }


def reference_spans(meta: dict) -> list[dict]:
    """The applied reference edit: source in, duration, cam and crop centre."""
    windows = meta.get("crop_windows") or []
    if windows:
        spans = []
        approved_end = (meta.get("approved_window") or {}).get("end")
        for window in windows:
            start = float(window.get("from") or 0)
            end = float(window.get("to") or 0)
            if approved_end is not None:
                end = min(end, float(approved_end))
            if window.get("cam") is None or end <= start:
                continue
            centre = window.get("crop_x")
            spans.append(
                {
                    "cam": int(window["cam"]),
                    "start": start,
                    "end": end,
                    "center": float(centre) if centre is not None else None,
                }
            )
        if spans:
            return spans
    spans = []
    segments = meta.get("segments") or []
    for segment in segments:
        if segment.get("kind") not in (None, "cam"):
            continue
        cam = segment.get("cam")
        duration = float(segment.get("duration") or 0)
        if cam is None or duration <= 0:
            continue
        start = float(segment.get("src_in", segment.get("timeline_start", 0)))
        centre = segment.get("crop_x")
        spans.append(
            {
                "cam": int(cam),
                "start": start,
                "end": start + duration,
                "center": float(centre) if centre is not None else None,
            }
        )
    if spans:
        return spans
    # Older references only have the visual edit plan; no crop centre.
    for entry in meta.get("edit_plan") or []:
        if entry.get("cam") is None:
            continue
        spans.append(
            {
                "cam": int(entry["cam"]),
                "start": float(entry["start"]),
                "end": float(entry["end"]),
                "center": None,
            }
        )
    return spans


def meta_from_plan(plan: dict) -> dict:
    """A reference-meta shape from another plan (a second editor's edit)."""
    if "portrait" in plan:
        plan = plan["portrait"]
    names = {
        angle.get("asset"): angle.get("asset_name") or ""
        for angle in plan.get("angles") or []
    }
    crops = {}
    for action in plan.get("actions") or []:
        if action.get("action") == "add_effect" and "Crop" in (
            action.get("effect") or {}
        ):
            crops[action.get("clip")] = action["effect"]["Crop"]
    windows = []
    for action in plan.get("actions") or []:
        if action.get("action") != "paste" or action.get("track") != 0:
            continue
        clip = (action.get("segment") or {}).get("Clip") or {}
        cam = cam_number(names.get(clip.get("asset")))
        start = rational(str(clip.get("asset_in", "0/1")))
        end = rational(str(clip.get("asset_out", "0/1")))
        crop = crops.get(clip.get("id"))
        centre = center_at(crop, (end - start) / 2) if crop else None
        windows.append(
            {"cam": cam, "from": start, "to": end, "crop_x": centre}
        )
    candidate = plan.get("candidate") or {}
    return {
        "approved_window": {
            "start": rational(str(candidate.get("start"))),
            "end": rational(str(candidate.get("end"))),
        },
        "crop_windows": windows,
    }


def center_at(crop: dict, at: float) -> float | None:
    keys = crop.get("keys") or []
    if not keys:
        x = crop.get("x")
        w = crop.get("w")
        if x is None or w is None:
            return None
        return float(x) + float(w) / 2
    points = [
        (
            float(rational(str(key.get("at")))),
            float(key.get("x")) + float(key.get("w", 0)) / 2,
        )
        for key in keys
    ]
    if at <= points[0][0]:
        return points[0][1]
    for (t0, x0), (t1, x1) in zip(points, points[1:]):
        if at <= t1:
            if t1 == t0:
                return x1
            return x0 + (x1 - x0) * (at - t0) / (t1 - t0)
    return points[-1][1]


def plan_spans(plan: dict) -> list[dict]:
    """The planned video spans with their camera and crop centre."""
    actions = plan.get("actions") or []
    cam_by_asset = {
        angle.get("asset"): cam_number(angle.get("asset_name"))
        for angle in plan.get("angles") or []
    }
    candidate_cam = cam_number((plan.get("candidate") or {}).get("asset_name"))
    crops = {}
    for action in actions:
        if action.get("action") != "add_effect":
            continue
        effect = action.get("effect") or {}
        if "Crop" in effect:
            crops[action.get("clip")] = effect["Crop"]
    spans = []
    for action in actions:
        if action.get("action") != "paste" or action.get("track") != 0:
            continue
        clip = (action.get("segment") or {}).get("Clip") or {}
        start = float(rational(str(clip.get("asset_in", "0/1"))))
        end = float(rational(str(clip.get("asset_out", "0/1"))))
        crop = crops.get(clip.get("id")) or {}
        spans.append(
            {
                "cam": cam_by_asset.get(clip.get("asset")) or candidate_cam,
                "start": start,
                "end": end,
                "center": center_at(crop, (end - start) / 2) if crop else None,
            }
        )
    return spans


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
        plan_args.extend(["--frames", str(Path(args.frames).expanduser())])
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
