"""Transcription sidecar (mlx-whisper on Apple Silicon).

Usage:
  python3 python/ml/transcribe.py --in mic16k.wav --out-dir DIR [--model ...]
         [--ranges "0:722,722:5556"] [--chunk-s 600]
         [--glossary "DMC, pinking shears"] [--language en]

Writes ``transcript.jsonl`` (``{start,end,text,words}``) plus
``transcript.srt`` (word-timestamp aware) into ``--out-dir``. nile reads the
JSONL and stores the words in its content-addressed transcript store; the SRT
is a convenience copy for humans.

Long-form decoding is CHUNKED. A single 110-minute call let one bad (music /
silent slate) window derail the decoder for 16+ minutes; each chunk now stands
on its own (conditioning off) and cuts are placed in the quietest 0.1s window
within +/-5s of the target, so a chunk never opens mid-word. ``--ranges`` is a
comma-separated list of covered spans; ``nile transcribe --ranges`` parses the
action catalog's time grammar and passes the normalized list, while an absent
value decodes the whole file.

This is a port of the clipgen reference sidecar. The decoder call and the
chunking/quiet-cut behaviour are intentionally unchanged.
"""

import argparse
import json
import os
import sys


def to_srt_time(s):
    h = int(s // 3600)
    m = int((s % 3600) // 60)
    sec = s % 60
    return f"{h:02d}:{m:02d}:{sec:06.3f}".replace(".", ",")


def parse_ranges(s, duration):
    if not s:
        return [(0.0, duration)]
    out = []
    for part in s.split(","):
        part = part.strip()
        if not part:
            continue
        a, b = part.split(":")
        a, b = max(0.0, float(a)), min(duration, float(b))
        if b > a:
            out.append((a, b))
    out.sort()
    merged = []
    for a, b in out:
        if merged and a <= merged[-1][1] + 0.05:
            merged[-1] = (merged[-1][0], max(merged[-1][1], b))
        else:
            merged.append((a, b))
    return merged or [(0.0, duration)]


def quiet_cut(audio, sr, target, lo, hi, search=5.0):
    """Nearest quiet point to ``target`` inside [lo,hi] (+/-search).

    Picks the 0.1s window with the lowest energy; ties break toward ``target``.
    Cutting in a pause avoids a chunk boundary that clips a spoken word.
    """
    import numpy as np

    a = int(max(lo, target - search) * sr)
    b = int(min(hi, target + search) * sr)
    if b - a < sr:
        return target
    seg = np.abs(audio[a:b])
    win = max(1, int(0.1 * sr))
    n = len(seg) // win
    if n < 2:
        return target
    energy = seg[: n * win].reshape(n, win).mean(axis=1)
    # Lowest energy wins, but prefer windows near the target: a cut 5s early is
    # worse than a slightly louder one at the intended point. Among windows
    # within 15% of the energy range, take the nearest to the target.
    e_lo, e_hi = float(energy.min()), float(energy.max())
    tol = e_lo + 0.15 * max(1e-9, e_hi - e_lo)
    idx = np.where(energy <= tol)[0]
    centers = (a + (idx + 0.5) * win) / sr
    best = int(idx[int(np.argmin(np.abs(centers - target)))])
    t = (a + best * win) / sr
    # Never make a chunk shorter than 20s or leave a sliver behind.
    if t - lo < 20 or hi - t < 20:
        return target
    return t


def transcribe_chunk(mlx_whisper, audio, sr, start, end, model, glossary="", language=""):
    clip = audio[int(start * sr): int(end * sr)]
    extra = {}
    # No cross-window prompt: one bad window must not poison the next.
    # Craft terms (DMC, pinking shears, French knot, ...) bias the decoder
    # without conditioning across windows.
    if glossary:
        extra["initial_prompt"] = glossary
    if language:
        extra["language"] = language
    out = mlx_whisper.transcribe(
        clip,
        path_or_hf_repo=model,
        word_timestamps=True,
        verbose=False,
        condition_on_previous_text=False,
        **extra,
    )
    segs = []
    for s in out.get("segments", []):
        segs.append({
            "start": round(float(s["start"]) + start, 3),
            "end": round(float(s["end"]) + start, 3),
            "text": s["text"].strip(),
            "words": [
                {
                    "w": w.get("word", ""),
                    "start": None if w.get("start") is None else round(float(w["start"]) + start, 3),
                    "end": None if w.get("end") is None else round(float(w["end"]) + start, 3),
                }
                for w in s.get("words", [])
            ],
        })
    return segs


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="wav", required=True)
    ap.add_argument("--out-dir", required=True)
    ap.add_argument("--model", default="mlx-community/whisper-large-v3-turbo")
    ap.add_argument(
        "--ranges",
        default="",
        help='comma-separated "start:end" seconds (camera coverage)',
    )
    ap.add_argument("--chunk-s", dest="chunk_s", type=float, default=600.0)
    ap.add_argument(
        "--glossary",
        default="",
        help="initial prompt: domain terms (craft vocabulary)",
    )
    ap.add_argument(
        "--language",
        default="",
        help="spoken language code (e.g. en); default: let the model detect",
    )
    args = ap.parse_args()

    try:
        import mlx_whisper
        import numpy as np
        import soundfile as sf
    except ImportError:
        print(
            "missing mlx-whisper/soundfile/numpy. Run: "
            "pip install -r python/ml/requirements.txt",
            file=sys.stderr,
        )
        sys.exit(2)

    audio, sr = sf.read(args.wav, dtype="float32", always_2d=False)
    if getattr(audio, "ndim", 1) > 1:
        audio = audio.mean(axis=1)
    duration = len(audio) / sr
    ranges = parse_ranges(args.ranges, duration)

    # Split each covered range into ~chunk_s pieces at quiet points.
    chunks = []
    for a, b in ranges:
        pos = a
        while pos < b - 0.1:
            target = min(b, pos + args.chunk_s)
            end = b if target >= b - 0.1 else quiet_cut(audio, sr, target, pos, b)
            chunks.append((pos, end))
            pos = end

    print(
        f"transcribing {len(chunks)} chunk(s) over "
        f"{sum(b-a for a,b in chunks):.0f}s of {duration:.0f}s audio "
        f"({len(ranges)} covered range(s))",
        flush=True,
    )
    segs = []
    for i, (a, b) in enumerate(chunks, 1):
        print(f"  chunk {i}/{len(chunks)}: {a:.1f}-{b:.1f}s", flush=True)
        segs.extend(
            transcribe_chunk(
                mlx_whisper, audio, sr, a, b, args.model, args.glossary, args.language
            )
        )
    # Sorting also drops a rare duplicate segment at a chunk seam.
    segs.sort(key=lambda s: (s["start"], s["end"]))
    dedup = []
    for s in segs:
        prev = dedup[-1] if dedup else None
        if (
            prev
            and abs(prev["start"] - s["start"]) < 0.05
            and abs(prev["end"] - s["end"]) < 0.05
        ):
            continue
        dedup.append(s)
    segs = dedup

    os.makedirs(args.out_dir, exist_ok=True)
    with open(os.path.join(args.out_dir, "transcript.jsonl"), "w") as f:
        for i, s in enumerate(segs):
            f.write(json.dumps({"id": i, **s}) + "\n")
    with open(os.path.join(args.out_dir, "transcript.srt"), "w") as f:
        for i, s in enumerate(segs, 1):
            f.write(
                f"{i}\n{to_srt_time(float(s['start']))} --> "
                f"{to_srt_time(float(s['end']))}\n{s['text']}\n\n"
            )
    print(f"wrote {len(segs)} segments")


if __name__ == "__main__":
    main()
