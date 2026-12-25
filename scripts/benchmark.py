#!/usr/bin/env python3
"""Public benchmark for nile's verifiable edit loop.

Builds the checked-in 2-cam show fixture in a throwaway directory, applies
each task's scripted actions over `nile serve --stdio`, and scores the result
on deterministic invariants (the project/expectation catalog) and perception
(`look.sheet`, `listen.transcript`, `listen.levels`, including the rendered
PPM pixels). No model or network is used.

Usage:
    python3 scripts/benchmark.py
    python3 scripts/benchmark.py --nile target/debug/nile --media-dir DIR
    NILE_BIN=target/release/nile scripts/benchmark.py --tasks FILE

With no --nile, the binary resolves from $NILE_BIN, then
target/debug/nile, target/release/nile, and finally `nile` on PATH.

The report is JSON on stdout; any failed check is explained in its entry and
the process exits 1. Setup errors exit 2.
"""

from __future__ import annotations

import argparse
import json
import os
import shutil
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


class BenchmarkError(RuntimeError):
    """A setup/runner fault, not a scored check failure."""


class RpcError(BenchmarkError):
    """The server refused one protocol call."""

    def __init__(self, error: dict):
        self.code = error.get("code")
        self.error_data = error.get("data")
        super().__init__(error.get("message", "protocol error"))



def resolve_nile(
    explicit: Path | None,
    root: Path = ROOT,
    env: dict[str, str] | None = None,
    which=shutil.which,
) -> Path:
    """Resolve the nile binary: explicit, $NILE_BIN, target, then PATH."""
    if explicit is not None:
        return explicit
    env = os.environ if env is None else env
    if env.get("NILE_BIN"):
        return Path(env["NILE_BIN"])
    for candidate in (
        root / "target" / "debug" / "nile",
        root / "target" / "release" / "nile",
    ):
        if candidate.is_file():
            return candidate
    found = which("nile")
    if found:
        return Path(found)
    return root / "target" / "debug" / "nile"


def ratio(value: str) -> Fraction:
    """Parse a wire rational (`"3/2"`, `"0.5"`) exactly."""
    return Fraction(str(value))


def check(name: str, dimension: str, passed: bool, detail: str) -> dict:
    return {
        "name": name,
        "dimension": dimension,
        "passed": bool(passed),
        "detail": detail,
    }


def run_process(argv: list[str], cwd: Path, what: str) -> str:
    result = subprocess.run(
        argv,
        cwd=cwd,
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        raise BenchmarkError(
            f"{what} failed ({result.returncode}):\n"
            f"{result.stdout}{result.stderr}"
        )
    return result.stdout


def generate_media(target: Path, media_dir: Path | None) -> None:
    """Copy fixture media, or generate the same synthetic 2-cam sources."""
    target.mkdir(parents=True, exist_ok=True)
    names = ("cam_a.mp4", "cam_b.mp4", "mic.m4a")
    if media_dir is not None:
        for name in names:
            source = media_dir / name
            if not source.is_file():
                raise BenchmarkError(f"media fixture is missing {source}")
            shutil.copy2(source, target / name)
        return
    ffmpeg = shutil.which("ffmpeg")
    if ffmpeg is None:
        raise BenchmarkError("ffmpeg is required to generate fixture media")

    def av(name: str, color: str, freq: str) -> None:
        picture = f"color=c={color}:s=320x240:d=6:r=30"
        tone = f"sine=frequency={freq}:duration=6"
        run_process(
            [
                ffmpeg,
                "-v",
                "error",
                "-y",
                "-f",
                "lavfi",
                "-i",
                picture,
                "-f",
                "lavfi",
                "-i",
                tone,
                "-c:v",
                "libx264",
                "-preset",
                "fast",
                "-crf",
                "23",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-b:a",
                "128k",
                str(target / name),
            ],
            target,
            f"ffmpeg fixture {name}",
        )

    av("cam_a.mp4", "red", "440")
    av("cam_b.mp4", "green", "660")
    run_process(
        [
            ffmpeg,
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=300:duration=6",
            "-c:a",
            "aac",
            str(target / "mic.m4a"),
        ],
        target,
        "ffmpeg fixture mic.m4a",
    )


def bootstrap(nile: Path, base: Path, spec: dict, media_dir: Path | None) -> dict:
    """Build the throwaway 2-cam project, transcript and audio product."""
    media = base / "media"
    generate_media(media, media_dir)
    edl = ROOT / spec["edl"]
    transcript_src = ROOT / spec["transcript"]
    if not edl.is_file():
        raise BenchmarkError(f"fixture EDL is missing {edl}")
    if not transcript_src.is_file():
        raise BenchmarkError(f"transcript fixture is missing {transcript_src}")
    shutil.copy2(edl, base / "show.edl")
    transcript = json.loads(transcript_src.read_text(encoding="utf-8"))
    # `analysis import` takes the wire words shape without the fixture's
    # convenience `asset` name.
    (base / "transcript-input.json").write_text(
        json.dumps({"words": transcript["words"]}) + "\n", encoding="utf-8"
    )
    for name in ("cam_a.mp4", "cam_b.mp4", "mic.m4a"):
        shutil.copy2(media / name, base / name)

    cli = [str(nile), "--project", "nile.json"]
    run_process(
        [*cli, "import-edl", "show.edl", "--media", ".", "--force"],
        base,
        "nile import-edl",
    )
    run_process([*cli, "track", "add", "audio"], base, "nile track add audio")
    run_process(
        [*cli, "add", "mic.m4a", "--track", "2", "--at", "0", "--in", "0", "--out", "6"],
        base,
        "nile add mic.m4a",
    )
    project = json.loads((base / "nile.json").read_text(encoding="utf-8"))
    assets = {
        Path(asset["path"]).name: asset["id"] for asset in project.get("media", [])
    }
    for required in ("cam_a.mp4", "cam_b.mp4", "mic.m4a"):
        if required not in assets:
            raise BenchmarkError(f"fixture project has no pooled {required}: {assets}")
    transcript_out = run_process(
        [
            *cli,
            "analysis",
            "import",
            "--asset",
            str(assets["cam_a.mp4"]),
            "transcript-input.json",
        ],
        base,
        "nile analysis import",
    ).strip()
    if not transcript_out.startswith("t1-"):
        raise BenchmarkError(f"analysis import returned no transcript hash: {transcript_out!r}")
    audio_spec = spec["audio"]
    audio_out = run_process(
        [
            *cli,
            "analysis",
            "analyze-audio",
            "--asset",
            str(assets[audio_spec["asset"]]),
            "--window",
            audio_spec["window"],
        ],
        base,
        "nile analysis analyze-audio",
    ).strip()
    if not audio_out.startswith("a1-"):
        raise BenchmarkError(f"audio analysis returned no product hash: {audio_out!r}")
    return {
        "assets": assets,
        "transcript": transcript_out,
        "audio_product": audio_out,
    }


class RpcSession:
    """One blocking protocol connection to `nile serve --stdio`."""

    def __init__(self, nile: Path, cwd: Path):
        self.proc = subprocess.Popen(
            [
                str(nile),
                "--project",
                "nile.json",
                "serve",
                "--stdio",
                "--no-lock",
            ],
            cwd=cwd,
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            text=True,
            bufsize=1,
        )
        self.next_id = 0
        self.hello = self.call("hello")

    def call(self, method: str, params: dict | None = None) -> dict:
        self.next_id += 1
        request = {
            "jsonrpc": "2.0",
            "id": self.next_id,
            "method": method,
        }
        if params is not None:
            request["params"] = params
        assert self.proc.stdin is not None and self.proc.stdout is not None
        self.proc.stdin.write(json.dumps(request) + "\n")
        self.proc.stdin.flush()
        while True:
            line = self.proc.stdout.readline()
            if not line:
                stderr = self.proc.stderr.read() if self.proc.stderr else ""
                raise BenchmarkError(
                    f"nile serve closed stdout during {method}: {stderr.strip()}"
                )
            try:
                message = json.loads(line)
            except json.JSONDecodeError as error:
                raise BenchmarkError(f"nile serve wrote non-JSON {line!r}: {error}") from error
            if message.get("id") != self.next_id:
                # Events/notifications arrive without a matching id.
                continue
            if "error" in message:
                raise RpcError(message["error"])
            return message.get("result", {})

    def close(self) -> None:
        if self.proc.stdin is not None:
            self.proc.stdin.close()
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        if self.proc.returncode != 0:
            stderr = self.proc.stderr.read() if self.proc.stderr else ""
            raise BenchmarkError(
                f"nile serve exited {self.proc.returncode}: {stderr.strip()}"
            )


def parse_ppm(data: bytes) -> tuple[int, int, bytes]:
    """Parse the P6 PPM headers nile's contact sheets write."""
    index = 0
    tokens: list[bytes] = []
    while len(tokens) < 4:
        while index < len(data) and data[index : index + 1].isspace():
            index += 1
        if index >= len(data):
            raise ValueError("truncated PPM header")
        if data[index : index + 1] == b"#":
            while index < len(data) and data[index : index + 1] != b"\n":
                index += 1
            continue
        start = index
        while index < len(data) and not data[index : index + 1].isspace():
            index += 1
        tokens.append(data[start:index])
    if tokens[0] != b"P6" or tokens[3] != b"255":
        raise ValueError(f"unexpected PPM header tokens {tokens!r}")
    width = int(tokens[1])
    height = int(tokens[2])
    if index < len(data) and data[index : index + 1].isspace():
        index += 1
    pixels = data[index:]
    if len(pixels) != width * height * 3:
        raise ValueError(
            f"PPM payload is {len(pixels)} bytes for {width}x{height}, expected {width * height * 3}"
        )
    return width, height, pixels


def classify_pixel(pixels: bytes, width: int, x: int, y: int) -> str:
    offset = (y * width + x) * 3
    r, g, b = pixels[offset : offset + 3]
    if r >= 180 and g <= 90 and b <= 90:
        return "red"
    if g >= 80 and r <= 90 and b <= 90:
        return "green"
    if r <= 60 and g <= 60 and b <= 60:
        return "black"
    return f"other({r},{g},{b})"


def rpc_check(
    rpc: RpcSession, check_payload: dict, detail: str | None = None
) -> tuple[bool, str]:
    verdict = rpc.call("expectation.check", {"check": check_payload, "sequence": 1})
    passed = verdict.get("result") == "pass"
    detail = detail or verdict.get("detail") or str(verdict.get("result"))
    return passed, detail


def score_sheet(rpc: RpcSession, expected: dict, workdir: Path) -> tuple[bool, str]:
    params = {
        "sequence": 1,
        "cuts": bool(expected.get("cuts", False)),
        "columns": expected["columns"],
        "width": expected["width"],
        "height": expected["height"],
    }
    if expected.get("times"):
        params["times"] = expected["times"]
    reply = rpc.call("look.sheet", params)
    cells = reply.get("cells", [])
    frames = [cell.get("frame") for cell in cells]
    times = [cell.get("time") for cell in cells]
    labels = [cell.get("label") for cell in cells]
    if frames != expected["frames"]:
        return False, f"frames {frames} != expected {expected['frames']}"
    if [ratio(value) for value in times] != [ratio(v) for v in expected["times"]]:
        return False, f"times {times} != expected {expected['times']}"
    if labels != expected["labels"]:
        return False, f"labels {labels} != expected {expected['labels']}"
    if reply.get("format") != "ppm" or reply.get("columns") != expected["columns"]:
        return False, f"sheet format/columns {reply.get('format')}/{reply.get('columns')}"
    columns = reply["columns"]
    cell_width = reply["cell_width"]
    cell_height = reply["cell_height"]
    if cell_width != expected["width"] or cell_height != expected["height"]:
        return False, (
            f"cell size {cell_width}x{cell_height} != expected "
            f"{expected['width']}x{expected['height']}"
        )
    rows = (len(cells) + columns - 1) // columns
    if reply.get("width") != columns * cell_width or reply.get("height") != rows * cell_height:
        return False, f"sheet dimensions {reply.get('width')}x{reply.get('height')}"
    image = Path(reply["image"])
    if not image.is_absolute():
        image = workdir / image
    if not image.is_file():
        return False, f"sheet image is missing: {image}"
    blob = image.read_bytes()
    if reply.get("bytes") != len(blob):
        return False, f"sheet bytes {reply.get('bytes')} != file size {len(blob)}"
    width, height, pixels = parse_ppm(blob)
    if (width, height) != (reply["width"], reply["height"]):
        return False, f"PPM is {width}x{height}, reply says {reply['width']}x{reply['height']}"
    colors = []
    for index in range(len(cells)):
        col = index % columns
        row = index // columns
        cx = col * cell_width + cell_width // 2
        cy = row * cell_height + cell_height // 2
        colors.append(classify_pixel(pixels, width, cx, cy))
    if colors != expected["colors"]:
        return False, f"cell colors {colors} != expected {expected['colors']}"
    return True, (
        f"{len(cells)} cells, {width}x{height} PPM, frames={frames}, "
        f"colors={','.join(colors)}"
    )


def score_transcript(rpc: RpcSession, expected: dict, assets: dict) -> tuple[bool, str]:
    asset = assets.get(expected["asset"])
    if asset is None:
        return False, f"fixture asset {expected['asset']!r} is not pooled"
    reply = rpc.call(
        "listen.transcript",
        {
            "asset": asset,
            "start": expected["start"],
            "duration": expected["duration"],
            "max_words": expected["max_words"],
        },
    )
    words = [word.get("text") for word in reply.get("words", [])]
    if words != expected["words"]:
        return False, f"words {words} != expected {expected['words']}"
    if reply.get("total_words") != expected["total_words"]:
        return False, f"total words {reply.get('total_words')} != {expected['total_words']}"
    if reply.get("truncated") != expected["truncated"]:
        return False, f"truncated {reply.get('truncated')} != {expected['truncated']}"
    if reply.get("asset") != asset or not str(reply.get("transcript", "")).startswith("t1-"):
        return False, f"transcript identity/asset mismatch: {reply}"
    if ratio(reply.get("start", "0/1")) != ratio(expected["start"]):
        return False, f"transcript start {reply.get('start')} != {expected['start']}"
    if ratio(reply.get("end", "0/1")) != ratio(expected["end"]):
        return False, f"transcript end {reply.get('end')} != {expected['end']}"
    silences = [
        [ratio(item["start"]), ratio(item["end"])]
        for item in reply.get("silences", [])
    ]
    expected_silences = [
        [ratio(item[0]), ratio(item[1])] for item in expected["silences"]
    ]
    if silences != expected_silences:
        return False, f"silences {silences} != expected {expected_silences}"
    return True, f"{len(words)} words, {len(silences)} silence(s), truncated={expected['truncated']}"


def score_levels(
    rpc: RpcSession, expected: dict, assets: dict, product: str
) -> tuple[bool, str]:
    reply = rpc.call(
        "listen.levels",
        {
            "product": product,
            "start": expected["start"],
            "duration": expected["duration"],
            "max_windows": expected["max_windows"],
        },
    )
    windows = reply.get("windows", [])
    if reply.get("product") != product:
        return False, f"levels product {reply.get('product')} != {product}"
    if ratio(reply.get("start", "0/1")) != ratio(expected["start"]):
        return False, f"levels start {reply.get('start')} != {expected['start']}"
    if ratio(reply.get("end", "0/1")) != ratio(expected["end"]):
        return False, f"levels end {reply.get('end')} != {expected['end']}"
    if len(windows) != expected["windows"]:
        return False, f"window count {len(windows)} != {expected['windows']}"
    if reply.get("total_windows") != expected["total_windows"]:
        return False, f"total windows {reply.get('total_windows')} != {expected['total_windows']}"
    if reply.get("truncated") != expected["truncated"]:
        return False, f"levels truncated {reply.get('truncated')} != {expected['truncated']}"
    summary = reply.get("summary", {})
    if (
        summary.get("windows") != len(windows)
        or summary.get("silent_windows") != 0
        or (summary.get("min_peak_millionths") or 0) < expected["min_peak_millionths"]
    ):
        return False, f"level summary mismatch: {summary}"
    width = ratio(expected["window"])
    previous_end = ratio(expected["start"])
    for index, window in enumerate(windows):
        start = ratio(window["start"])
        end = ratio(window["end"])
        if start != previous_end:
            return False, f"level window {index} starts {start}, expected {previous_end}"
        if end - start != width:
            return False, f"level window {index} has width {end - start}, expected {width}"
        previous_end = end
    return True, (
        f"{len(windows)}/{reply.get('total_windows')} windows of {width}s, "
        f"min_peak={summary.get('min_peak_millionths')}, truncated={expected['truncated']}"
    )


def run_task(
    nile: Path, task: dict, base: Path, meta: dict, tmp_root: Path
) -> dict:
    work = tmp_root / f"task-{task['id']}"
    shutil.copytree(base, work)
    checks: list[dict] = []
    session = None
    try:
        session = RpcSession(nile, work)
        base_revision = session.hello["revision"]
        applied = session.call(
            "action.apply",
            {"base_revision": base_revision, "actions": task["actions"]},
        )
        checks.append(
            check(
                "edit.apply",
                "invariant",
                applied.get("changed") is True
                and int(applied.get("revision", base_revision)) > base_revision,
                f"revision {base_revision} -> {applied.get('revision')}, changed={applied.get('changed')}",
            )
        )
        after_edit = applied.get("revision", base_revision)
        expected = task["checks"]

        for name, payload in (
            ("clamp_invariants", {"name": "clamp_invariants"}),
            ("sync", {"name": "sync"}),
            (
                "duration",
                {
                    "name": "duration",
                    "min": expected["duration"]["min"],
                    "max": expected["duration"]["max"],
                },
            ),
        ):
            passed, detail = rpc_check(session, payload)
            checks.append(check(f"invariant.{name}", "invariant", passed, detail))

        for name, dimension, fn in (
            ("look_sheet", "perception", lambda: score_sheet(session, expected["sheet"], work)),
            (
                "listen_transcript",
                "perception",
                lambda: score_transcript(session, expected["transcript"], meta["assets"]),
            ),
            (
                "listen_levels",
                "perception",
                lambda: score_levels(
                    session, expected["levels"], meta["assets"], meta["audio_product"]
                ),
            ),
        ):
            try:
                passed, detail = fn()
            except (RpcError, BenchmarkError, ValueError) as error:
                passed, detail = False, f"{type(error).__name__}: {error}"
            checks.append(check(name, dimension, passed, detail))

        hello = session.call("hello")
        checks.append(
            check(
                "read_only",
                "invariant",
                hello.get("revision") == after_edit,
                f"revision stayed {after_edit} (got {hello.get('revision')}) after review reads",
            )
        )
        session.close()
        session = None
    except (RpcError, BenchmarkError, ValueError) as error:
        checks.append(check("task.error", "invariant", False, f"{type(error).__name__}: {error}"))
        if session is not None:
            try:
                session.close()
            except BenchmarkError:
                pass
        session = None
    passed = bool(checks) and all(item["passed"] for item in checks)
    passed_count = sum(1 for item in checks if item["passed"])
    return {
        "id": task["id"],
        "brief": task["brief"],
        "passed": passed,
        "score": passed_count / len(checks) if checks else 0.0,
        "checks": checks,
    }


def summarize(fixture: str, task_results: list[dict]) -> dict:
    """Combine task checks into invariant/perception scores and a total."""
    dimensions = {
        "invariant": {"passed": 0, "total": 0},
        "perception": {"passed": 0, "total": 0},
    }
    for task in task_results:
        for item in task["checks"]:
            bucket = dimensions[item["dimension"]]
            bucket["total"] += 1
            if item["passed"]:
                bucket["passed"] += 1
    for bucket in dimensions.values():
        bucket["score"] = bucket["passed"] / bucket["total"] if bucket["total"] else 0.0
    total_passed = sum(bucket["passed"] for bucket in dimensions.values())
    total = sum(bucket["total"] for bucket in dimensions.values())
    task_passed = sum(1 for task in task_results if task["passed"])
    score = (
        (dimensions["invariant"]["score"] + dimensions["perception"]["score"]) / 2
        if task_results
        else 0.0
    )
    return {
        "schema": "nile.benchmark/1",
        "fixture": fixture,
        "tasks": task_results,
        "summary": {
            "tasks": len(task_results),
            "tasks_passed": task_passed,
            "checks": {"passed": total_passed, "total": total},
            "invariants": dimensions["invariant"],
            "perception": dimensions["perception"],
            "score": score,
            "passed": total > 0 and total_passed == total,
        },
    }


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--nile",
        type=Path,
        default=None,
        help=(
            "nile binary (default: $NILE_BIN, target/debug/nile, "
            "target/release/nile, or nile on PATH)"
        ),
    )
    parser.add_argument(
        "--tasks",
        type=Path,
        default=ROOT / "scripts/fixtures/benchmark.json",
        help="checked-in benchmark task fixture",
    )
    parser.add_argument(
        "--media-dir",
        type=Path,
        help="reuse cam_a.mp4/cam_b.mp4/mic.m4a instead of generating them",
    )
    parser.add_argument(
        "--keep",
        type=Path,
        help="write the throwaway fixtures under this directory instead of a tempdir",
    )
    args = parser.parse_args(argv)
    nile = resolve_nile(args.nile)
    if not nile.is_absolute():
        nile = Path.cwd() / nile
    if not nile.is_file():
        print(
            f"benchmark: nile binary is missing: {nile} (build it or pass --nile)",
            file=sys.stderr,
        )
        return 2
    try:
        spec = json.loads(args.tasks.read_text(encoding="utf-8"))
        if spec.get("schema") != "nile.benchmark/1":
            raise BenchmarkError(f"unsupported benchmark schema {spec.get('schema')!r}")
        context = tempfile.TemporaryDirectory(prefix="nile-benchmark-") if args.keep is None else None
        root = Path(context.name) if context else args.keep
        if args.keep is not None:
            if root.exists():
                raise BenchmarkError(
                    f"--keep path already exists: {root} (pass a new directory)"
                )
            root.mkdir(parents=True)
        base = root / "base"
        meta = bootstrap(nile, base, spec, args.media_dir)
        results = [
            run_task(nile, task, base, meta, root) for task in spec["tasks"]
        ]
        report = summarize(spec["fixture"], results)
        if context is not None:
            context.cleanup()
    except (BenchmarkError, OSError, json.JSONDecodeError, KeyError, ValueError) as error:
        print(f"benchmark: {error}", file=sys.stderr)
        return 2
    print(json.dumps(report, indent=2))
    return 0 if report["summary"]["passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
