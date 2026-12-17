#!/usr/bin/env python3
"""Sparse visual evidence for the course verifier.

Reads PPM frames written by `nile frames` and emits the frame rows
`score_evidence` consumes: luma, temporal motion and face boxes.

Pure stdlib for luma/motion; face detection is optional. It prefers YuNet
when `--face-model` names an ONNX model (or `models/
face_detection_yunet_2023mar.onnx` sits beside this script), falls back to
OpenCV 4's Haar cascade, and reports `facesAvailable: false` when neither
backend is usable. YuNet rows also carry a gaze `yaw`; with a 68-landmark
regressor (`--landmark-model`, or `models/face_landmarker_68.onnx` beside the
script) each face gets a mouth-aspect `mar` for speaker-side inference. A
first frame in each camera group has no predecessor, so its activity is null.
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
    # PPM ends its header with exactly one whitespace byte after maxval; every
    # following byte is raster. Extra whitespace is image data, not padding, so
    # an oversized or truncated file is an error rather than a guess.
    raster = data[index:index + expected]
    if len(raster) != expected or index + expected != len(data):
        raise ValueError(f"{path}: truncated or oversized pixels")
    return width, height, raster

def luma_rows(width, height, pixels):
    rows = []
    for offset in range(0, width * height * 3, 3):
        r, g, b = pixels[offset], pixels[offset + 1], pixels[offset + 2]
        rows.append(0.2126 * r + 0.7152 * g + 0.0722 * b)
    return rows


def luma_thirds(rows, width, height):
    """Mean luma of the left, centre and right thirds.

    `luma3` is the planner's brightness signal (a factory/office backdrop
    pumping is a crop problem, not a face one). A column belongs to the third
    its centre falls in, matching the planner's 1/3-2/3 arcs; a raster too
    narrow to split repeats its mean. Zero or short rasters yield zeroes.
    """
    if width <= 0 or height <= 0 or len(rows) < width * height:
        return [0.0, 0.0, 0.0]
    if width < 3:
        mean = round(sum(rows) / len(rows), 1)
        return [mean, mean, mean]
    totals = [0.0, 0.0, 0.0]
    counts = [0, 0, 0]
    for y in range(height):
        base = y * width
        for x in range(width):
            centre = (x + 0.5) * 3
            third = 0 if centre < width else (1 if centre < 2 * width else 2)
            totals[third] += rows[base + x]
            counts[third] += 1
    return [
        round(total / count, 1) if count else 0.0
        for total, count in zip(totals, counts)
    ]


def _region_from_columns(counts, ys, width, height, samples, lo=0, hi=None):
    hi = width if hi is None else hi
    if not counts or samples <= 0 or hi <= lo:
        return None
    window = max(3, (width // 20) | 1)
    half = window // 2
    smooth = [
        sum(counts[max(lo, x - half):min(hi, x + half + 1)]) for x in range(width)
    ]
    peak = max(smooth) if smooth else 0
    if peak <= 0:
        return None
    hot = [x for x, value in enumerate(smooth) if value > peak * 0.35]
    if not hot:
        return None
    hot = [x for x in hot if lo <= x < hi]
    if not hot:
        return None
    runs = []
    start = previous = hot[0]
    for x in hot[1:]:
        if x - previous > 1:
            runs.append((start, previous))
            start = x
        previous = x
    runs.append((start, previous))
    interior = [run for run in runs if 0.06 <= (run[0] / width) and (run[1] / width) <= 0.94]
    run = max(interior or runs, key=lambda r: sum(smooth[r[0]:r[1] + 1]))
    left, right = run
    total = sum(counts[left:right + 1])
    if total <= 0:
        return None
    x = sum((x + 0.5) * counts[x] for x in range(left, right + 1)) / total / width
    y = sum(ys[x] for x in range(left, right + 1)) / total / height
    return {"x": round(x, 4), "y": round(y, 4), "frac": round(total / samples, 4)}


def work_regions(width, height, pixels, step=2):
    """Warm/material, vivid and pale regions: where the hands and work are.

    `material` mirrors clipgen's warm-column region (skin/pink catches hands);
    `vivid` catches saturated work objects outside skin; `pale` catches bright
    neutral workpieces (white petals, paper, pale material).  All are
    normalized centroids, so a crop can follow the action instead of a
    changed-pixel blob. Pure stdlib; sampled on a coarse grid.
    """
    warm_cols = [0] * width
    warm_ys = [0.0] * width
    vivid_cols = [0] * width
    vivid_ys = [0.0] * width
    pale_cols = [0] * width
    pale_ys = [0.0] * width
    samples = 0
    for y in range(0, height, step):
        base = y * width
        for x in range(0, width, step):
            offset = (base + x) * 3
            r, g, b = pixels[offset], pixels[offset + 1], pixels[offset + 2]
            mx = max(r, g, b)
            mn = min(r, g, b)
            samples += 1
            skin = (
                r > 95 and g > 40 and b > 20 and mx - mn > 15
                and abs(r - g) > 15 and r > g and r > b
            )
            pink = r > 150 and r - g > 18 and r - b > 8 and g > 90
            if skin or pink:
                warm_cols[x] += 1
                warm_ys[x] += y
            elif mx > 70 and (mx - mn) / mx > 0.45:
                vivid_cols[x] += 1
                vivid_ys[x] += y
            elif mx > 150 and mn > 120 and mx - mn < 45:
                pale_cols[x] += 1
                pale_ys[x] += y
    material = _region_from_columns(warm_cols, warm_ys, width, height, samples)
    material_left = _region_from_columns(
        warm_cols, warm_ys, width, height, samples, 0, width // 2
    )
    material_right = _region_from_columns(
        warm_cols, warm_ys, width, height, samples, width // 2, width
    )
    vivid = _region_from_columns(vivid_cols, vivid_ys, width, height, samples)
    pale = _region_from_columns(pale_cols, pale_ys, width, height, samples)
    return vivid, material, material_left, material_right, pale


def motion_centroid(rows, prior, width, height, threshold=12.0):
    """Centre of the changed pixels: the moving hands/tools in the shot."""
    total = 0.0
    sx = 0.0
    sy = 0.0
    count = 0
    for index, (now, before) in enumerate(zip(rows, prior)):
        delta = abs(now - before)
        if delta <= threshold:
            continue
        total += delta
        count += 1
        sx += (index % width) * delta
        sy += (index // width) * delta
    if total <= 0.0:
        return None
    return {
        "x": round(sx / total / width, 3),
        "y": round(sy / total / height, 3),
        "frac": round(count / (width * height), 4),
    }


def face_detector(model=None):
    explicit = model is not None
    try:
        import cv2
    except Exception as error:
        if explicit:
            raise ValueError(
                "--face-model needs OpenCV (cv2 is not installed)"
            ) from error
        return None
    default_model = os.path.join(
        os.path.dirname(os.path.abspath(__file__)),
        "models",
        "face_detection_yunet_2023mar.onnx",
    )
    model = model or default_model
    if explicit:
        if not os.path.exists(model):
            raise ValueError(f"face model not found: {model}")
        if not hasattr(cv2, "FaceDetectorYN"):
            raise ValueError("--face-model needs OpenCV's FaceDetectorYN")
        try:
            detector = cv2.FaceDetectorYN.create(
                model, "", (320, 320), score_threshold=0.6
            )
            return ("yunet", detector)
        except Exception as error:
            raise ValueError(f"face model failed to load: {error}") from error
    if hasattr(cv2, "FaceDetectorYN") and os.path.exists(model):
        try:
            detector = cv2.FaceDetectorYN.create(
                model, "", (320, 320), score_threshold=0.6
            )
            return ("yunet", detector)
        except Exception:
            pass
    if hasattr(cv2, "CascadeClassifier"):
        try:
            cascade = cv2.CascadeClassifier(
                cv2.data.haarcascades + "haarcascade_frontalface_default.xml"
            )
            if not cascade.empty():
                return ("haar", cascade)
        except Exception:
            pass
    return None


# FaceFusion ffhq_512 warp template (5 points): aligns YuNet's landmarks
# before the 5->68 regressor.
FFHQ512 = (
    (0.37691676, 0.46864664),
    (0.62285697, 0.46912813),
    (0.50123859, 0.61331904),
    (0.39308822, 0.72541100),
    (0.61150205, 0.72490465),
)


def landmark_path(model=None, face_model=None):
    """Where the landmark model should live, explicit or discovered."""
    if model is not None:
        return model
    if face_model is not None:
        sibling = os.path.join(
            os.path.dirname(os.path.abspath(face_model)),
            "face_landmarker_68.onnx",
        )
        if os.path.exists(sibling):
            return sibling
    return os.path.join(
        os.path.dirname(os.path.abspath(__file__)),
        "models",
        "face_landmarker_68.onnx",
    )


def landmark_model(model=None, face_model=None):
    """ONNX session for the 5->68 landmark regressor, or None when absent.

    Without an explicit path, look beside the face model first (clipgen keeps
    the pair together), then beside this script.
    """
    explicit = model is not None
    try:
        import onnxruntime
    except Exception as error:
        if explicit:
            raise ValueError(
                "--landmark-model needs onnxruntime (onnxruntime is not installed)"
            ) from error
        return None
    model = landmark_path(model, face_model)
    if not os.path.exists(model):
        if explicit:
            raise ValueError(f"landmark model not found: {model}")
        return None
    try:
        return onnxruntime.InferenceSession(
            model, providers=["CPUExecutionProvider"]
        )
    except Exception as error:
        if explicit:
            raise ValueError(f"landmark model failed to load: {error}") from error
        return None


def mouth_ratio(p68):
    """Inner-lip gap over mouth width from 68 landmarks."""
    width = abs(float(p68[54][0]) - float(p68[48][0]))
    if width < 1e-6:
        return None
    return abs(float(p68[66][1]) - float(p68[62][1])) / width


def has_mouth_signal(backend, landmarks):
    """MAR needs YuNet's five landmarks; Haar boxes carry no mouth signal."""
    return landmarks is not None and backend == "yunet"


def rational_seconds(value):
    """A nile manifest time (`"30000/1001"`) as seconds."""
    if isinstance(value, str):
        numerator, separator, denominator = value.partition("/")
        if separator:
            return float(numerator) / float(denominator)
    return float(value)


def manifest_times(frames_dir):
    """Per-file source times from `nile frames`' manifest, when present."""
    path = os.path.join(frames_dir, "manifest.json")
    if not os.path.exists(path):
        return {}
    try:
        with open(path, encoding="utf-8") as handle:
            data = json.load(handle)
        times = {}
        for frame in data.get("frames", []):
            name = frame.get("file")
            time = frame.get("time")
            if not name or time is None:
                continue
            times[name] = rational_seconds(time)
        return times
    except Exception:
        return {}


def mouth_aspect_ratio(session, lm5):
    """MAR from YuNet's 5 landmarks, aligned to the ffhq_512 template.

    The regressor expects normalized [0,1] coordinates, not 512-pixel space:
    feeding pixels returns garbage landmarks. Align in pixels (so RANSAC's
    threshold is meaningful), divide back to [0,1], then infer.
    """
    import cv2
    import numpy as np

    warp = np.array(FFHQ512, dtype=np.float32) * 512
    matrix = cv2.estimateAffinePartial2D(
        lm5.astype(np.float32), warp, method=cv2.RANSAC, ransacReprojThreshold=100
    )[0]
    if matrix is None:
        return None
    aligned = (
        cv2.transform(lm5.reshape(1, -1, 2).astype(np.float32), matrix).reshape(-1, 2)
        / 512.0
    )
    p68 = session.run(
        None, {"input": aligned.reshape(1, 5, 2).astype(np.float32)}
    )[0][0]
    return mouth_ratio(p68)


def lower_face_motion(rows, prior, width, height, face, prior_face):
    """Mean absolute luma change in the mouth/jaw ROI between two frames.

    Faces are aligned by their normalized box centre and size so small head
    shifts do not read as speech; the ROI spans the centre/lower face where
    the mouth moves. Both rasters must be the same sampled grid. Returns a
    rounded 0..255 mean absolute difference, or None when no pixels overlap.
    """
    if (
        width <= 0
        or height <= 0
        or len(rows) != width * height
        or len(prior) != len(rows)
    ):
        return None

    def sample(buffer, box, u, v):
        cx, cy, bw, bh = box
        x = int(round((cx + u * bw) * width - 0.5))
        y = int(round((cy + v * bh) * height - 0.5))
        if x < 0 or x >= width or y < 0 or y >= height:
            return None
        return buffer[y * width + x]

    total = 0.0
    count = 0
    for gy in range(10):
        v = 0.05 + 0.43 * (gy + 0.5) / 10
        for gx in range(20):
            u = -0.45 + 0.90 * (gx + 0.5) / 20
            now = sample(rows, face, u, v)
            before = sample(prior, prior_face, u, v)
            if now is None or before is None:
                continue
            total += abs(now - before)
            count += 1
    return round(total / count, 4) if count else None


def yunet_face(row, width, height, mar=None):
    """One YuNet row as a normalized face box, with yaw and optional MAR."""
    x, y, w, h = (float(row[0]), float(row[1]), float(row[2]), float(row[3]))
    face = {
        "x": round((x + w / 2) / width, 4),
        "y": round((y + h / 2) / height, 4),
        "w": round(w / width, 4),
        "h": round(h / height, 4),
    }
    # Gaze proxy: the nose offset from the eye midpoint, over the face width.
    if len(row) >= 14 and w > 1e-6:
        right_eye_x, left_eye_x, nose_x = float(row[4]), float(row[6]), float(row[8])
        face["yaw"] = round(
            (nose_x - (right_eye_x + left_eye_x) / 2) / w, 4
        )
    if mar is not None:
        face["mar"] = round(float(mar), 4)
    return face


def face_boxes(path, width, height, detector, landmarks=None):
    if detector is None:
        return []
    backend, model = detector
    import cv2

    image = cv2.imread(path)
    if image is None:
        return []
    if backend == "yunet":
        model.setInputSize((width, height))
        _, faces = model.detect(image)
        if faces is None:
            return []
        out = []
        for row in faces:
            mar = None
            if landmarks is not None and len(row) >= 14:
                import numpy as np

                try:
                    mar = mouth_aspect_ratio(
                        landmarks,
                        np.array(row[4:14], dtype=np.float32).reshape(5, 2),
                    )
                except Exception:
                    mar = None
            out.append(yunet_face(row, width, height, mar))
        return out
    gray = cv2.cvtColor(image, cv2.COLOR_BGR2GRAY)
    faces = model.detectMultiScale(
        gray, scaleFactor=1.1, minNeighbors=4, minSize=(24, 24)
    )
    return [
        {
            "x": round(float(x + w / 2) / width, 4),
            "y": round(float(y + h / 2) / height, 4),
            "w": round(float(w) / width, 4),
            "h": round(float(h) / height, 4),
        }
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
    parser.add_argument("--face-model")
    parser.add_argument("--landmark-model")
    args = parser.parse_args()
    if args.face_model and not args.faces:
        parser.error("--face-model needs --faces")
    if args.landmark_model and not args.faces:
        parser.error("--landmark-model needs --faces")

    detector = face_detector(args.face_model) if args.faces else None
    faces_available = detector is not None if args.faces else None
    landmarks = (
        landmark_model(args.landmark_model, args.face_model)
        if args.faces
        else None
    )
    mouth_ready = has_mouth_signal(
        detector[0] if detector else None, landmarks
    )
    times = manifest_times(args.frames_dir)

    files = sorted(
        os.path.join(args.frames_dir, name)
        for name in os.listdir(args.frames_dir)
        if name.endswith(".ppm") and name.startswith(("cam", "frame"))
    )
    previous = {}
    previous_faces = {}
    frames = []
    picks = []
    for path in files:
        name = os.path.basename(path)
        group, cam = group_and_cam(name, args.cam)
        width, height, pixels = read_ppm(path)
        rows = luma_rows(width, height, pixels)
        luma = round(sum(rows) / len(rows), 3) if rows else 0.0
        activity = None
        motion = None
        prior = previous.get(group)
        mouth_prior = previous_faces.get(group)
        if prior is not None and len(prior) == len(rows):
            diff = sum(abs(a - b) for a, b in zip(rows, prior)) / len(rows)
            activity = {"mag": round(diff * 10000.0, 1)}
            motion = motion_centroid(rows, prior, width, height)
        vivid, material, material_left, material_right, pale = work_regions(
            width, height, pixels
        )
        faces = face_boxes(path, width, height, detector, landmarks) if args.faces else []
        if prior is not None and mouth_prior:
            for face in faces:
                match = min(
                    mouth_prior,
                    key=lambda old: abs(old["x"] - face["x"]),
                    default=None,
                )
                if match is None:
                    continue
                if (
                    abs(match["x"] - face["x"]) > 0.15
                    or abs(match["w"] - face["w"]) > 0.08
                ):
                    continue
                value = lower_face_motion(
                    rows,
                    prior,
                    width,
                    height,
                    (face["x"], face["y"], face["w"], face["h"]),
                    (match["x"], match["y"], match["w"], match["h"]),
                )
                if value is not None:
                    face["mouth_motion"] = value
        previous[group] = rows
        if args.faces:
            previous_faces[group] = faces
        row = {
            "file": name,
            "cam": cam,
            "luma": luma,
            "luma3": luma_thirds(rows, width, height),
            "activity": activity,
            "motion": motion,
            "vivid": vivid,
            "material": material,
            "material_left": material_left,
            "material_right": material_right,
            "pale": pale,
            "faces": faces,
        }
        if name in times:
            row["t"] = times[name]
        frames.append(row)
        picks.append((name, path))

    if args.sheet:
        write_sheet(picks, args.sheet)
    text = json.dumps(
        {
            "frames": frames,
            "facesAvailable": faces_available,
            "faceBackend": detector[0] if detector else None,
            "mouthAvailable": mouth_ready,
        },
        separators=(",", ":"),
    )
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
