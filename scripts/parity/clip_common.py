"""Shared paths, process and rational helpers for clip parity."""

from __future__ import annotations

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


def check_frame_rows(path: Path) -> None:
    """`plan --frames` needs a finite three-number `luma3` on every row;
    `vivid`/`subject` are optional and reported for visibility."""
    data = load(path)
    rows = data.get("frames") if isinstance(data, dict) else data
    if not rows:
        fail(f"{path}: no frame rows")
    keys = set()
    for index, row in enumerate(rows):
        luma3 = row.get("luma3")
        if (
            not isinstance(luma3, list)
            or len(luma3) != 3
            or not all(
                isinstance(value, (int, float)) and math.isfinite(value)
                for value in luma3
            )
        ):
            fail(f"{path}: row {index} lacks a finite three-number luma3")
        keys.update(key for key in ("luma3", "vivid", "subject") if key in row)
    print(f"clip-parity: frame rows {sorted(keys)}", file=sys.stderr)
