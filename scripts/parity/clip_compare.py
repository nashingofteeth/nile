"""Compare a clip plan with the reference selection and edit."""

from __future__ import annotations

import re
from fractions import Fraction
from pathlib import Path

from .clip_common import close, fail, rational, rat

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
