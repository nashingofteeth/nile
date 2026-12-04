#!/usr/bin/env python3
"""Sparse visual evidence for the course verifier.

Reads PPM frames written by `nile frames` and emits the frame rows
`score_evidence` consumes: luma, temporal motion and face boxes.

Pure stdlib for luma/motion; face detection is optional when OpenCV is
installed (Haar cascade, no model files). A first frame in each camera group
has no predecessor, so its activity is null.
"""
import argparse
import json
import os
import re
import sys


def read_ppm(path):
    with open(path, "rb") as handle:
        data = handle.read()
    if not data.startswith(b"P6"):
        raise ValueError(f"{path}: expected a binary PPM (P6)")
    fields = []
    index = 2
    while len(fields) < 3:
        while index < len(data) and data[index:index + 1].isspace():
            index += 1
        if data[index:index + 1] == b"#":
            while index < len(data) and data[index:index + 1] != b"\n":
                index += 1
            continue
        start = index
        while index < len(data) and not data[index:index + 1].isspace():
            index += 1
        fields.append(int(data[start:index]))
    index += 1
    width, height, maxval = fields
    if maxval != 255:
        raise ValueError(f"{path}: only 8-bit PPM is supported")
    expected = width * height * 3
    raster = data[index:]
    # One whitespace byte separates the header from the raster. A foreign
    # writer may append trailing whitespace/comments, or leave extra header
    # whitespace before the pixels. Prefer the exact raster with a benign tail;
    # only skip leading padding when that fails.
    if len(raster) > expected and trailing_noise(raster[expected:]):
        return width, height, raster[:expected]
    while len(raster) > expected:
        if raster[:1].isspace():
            raster = raster[1:]
            continue
        if raster[:1] == b"#":
            newline = raster.find(b"\n")
            if newline < 0:
                break
            raster = raster[newline + 1:]
            continue
        break
    if len(raster) != expected:
        raise ValueError(f"{path}: truncated or oversized pixels")
    return width, height, raster


def trailing_noise(data):
    index = 0
    while index < len(data):
        if data[index:index + 1].isspace():
            index += 1
            continue
        if data[index:index + 1] == b"#":
            newline = data.find(b"\n", index)
            if newline < 0:
                return False
            index = newline + 1
            continue
        return False
    return True


def luma_rows(width, height, pixels):
    rows = []
    for offset in range(0, width * height * 3, 3):
        r, g, b = pixels[offset], pixels[offset + 1], pixels[offset + 2]
        rows.append(0.2126 * r + 0.7152 * g + 0.0722 * b)
    return rows


def face_boxes(path, width, height):
    try:
        import cv2
    except Exception:
        return []
    cascade = getattr(face_boxes, "cascade", None)
    if cascade is None:
        cascade = cv2.CascadeClassifier(
            cv2.data.haarcascades + "haarcascade_frontalface_default.xml"
        )
        face_boxes.cascade = cascade
    if cascade.empty():
        return []
    image = cv2.imread(path)
    if image is None:
        return []
    gray = cv2.cvtColor(image, cv2.COLOR_BGR2GRAY)
    faces = cascade.detectMultiScale(gray, scaleFactor=1.1, minNeighbors=4, minSize=(24, 24))
    return [
        {"x": round(float(x + w / 2) / width, 4), "y": round(float(y + h / 2) / height, 4),
         "w": round(float(w) / width, 4), "h": round(float(h) / height, 4)}
        for (x, y, w, h) in faces
    ]


def group_and_cam(name, fallback_cam=None):
    group = re.sub(r"_\d+\.ppm$", "", os.path.basename(name))
    match = re.match(r"cam(\d+)(?:_|$)", group)
    if match:
        return group, int(match.group(1))
    if fallback_cam is not None:
        return f"cam{fallback_cam}", fallback_cam
    return group, None


def write_sheet(frames, path):
    if not frames:
        raise ValueError("no frames to put on a contact sheet")
    picks = [frames[0]]
    if len(frames) > 1:
        picks.append(frames[len(frames) // 2])
    if len(frames) > 2:
        picks.append(frames[-1])
    tw, th, cols = 160, 90, 3
    width = tw * min(cols, len(picks))
    height = th
    out = bytearray(width * height * 3)
    for column, (name, pixels) in enumerate(picks):
        # Nearest-neighbour sample of the source grid into the tile.
        source = read_ppm(pixels)
        sw, sh, rgb = source
        for ty in range(th):
            sy = min(sh - 1, ty * sh // th)
            for tx in range(tw):
                sx = min(sw - 1, tx * sw // tw)
                src = (sy * sw + sx) * 3
                dst = (ty * width + column * tw + tx) * 3
                out[dst:dst + 3] = rgb[src:src + 3]
    with open(path, "wb") as handle:
        handle.write(b"P6\n%d %d\n255\n" % (width, height))
        handle.write(out)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--frames-dir", required=True)
    parser.add_argument("--out", default="-")
    parser.add_argument("--sheet")
    parser.add_argument("--cam", type=int)
    parser.add_argument("--faces", action="store_true")
    args = parser.parse_args()

    files = sorted(
        os.path.join(args.frames_dir, name)
        for name in os.listdir(args.frames_dir)
        if name.endswith(".ppm") and name.startswith(("cam", "frame"))
    )
    previous = {}
    frames = []
    picks = []
    for path in files:
        name = os.path.basename(path)
        group, cam = group_and_cam(name, args.cam)
        width, height, pixels = read_ppm(path)
        rows = luma_rows(width, height, pixels)
        luma = round(sum(rows) / len(rows), 3) if rows else 0.0
        activity = None
        prior = previous.get(group)
        if prior is not None and len(prior) == len(rows):
            diff = sum(abs(a - b) for a, b in zip(rows, prior)) / len(rows)
            activity = {"mag": round(diff * 10000.0, 1)}
        previous[group] = rows
        frames.append({
            "file": name,
            "cam": cam,
            "luma": luma,
            "activity": activity,
            "faces": face_boxes(path, width, height) if args.faces else [],
        })
        picks.append((name, path))

    if args.sheet:
        write_sheet(picks, args.sheet)
    text = json.dumps({"frames": frames}, separators=(",", ":"))
    if args.out == "-":
        print(text)
    else:
        with open(args.out, "w", encoding="utf-8") as handle:
            handle.write(text)
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except Exception as error:
        print(f"visual_cv: {error}", file=sys.stderr)
        sys.exit(1)
