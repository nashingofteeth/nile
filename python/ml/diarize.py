"""Speaker diarization sidecar (NVIDIA Nemotron-3-Diarization via transformers).

Usage:
  python3 python/ml/diarize.py --in mic16k.wav --out turns.jsonl [--model ...]

Writes JSONL: ``{"start":s,"end":e,"speaker":"speaker_0"}`` per turn. A
per-frame activity matrix is NOT emitted (too large) -- turns are enough for the
crop planner.

Why a dedicated model: mouth-motion pixels cannot reliably tell a talking host
from a fidgeting one; diarization answers "who spoke when" from audio. It is
non-gated (openmdw-1.1) and runs on CPU via transformers.

This is a port of the clipgen reference sidecar; the decoder is unchanged.
"""

import argparse
import json
import os
import sys


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--in", dest="wav", required=True, help="16k mono wav")
    ap.add_argument("--out", required=True, help="diarization.jsonl path")
    ap.add_argument("--model", default="nvidia/Nemotron-3-Diarization")
    args = ap.parse_args()

    try:
        import torch
        from transformers import AutoModelForAudioFrameClassification, AutoProcessor
        from transformers.audio_utils import load_audio
    except ImportError as e:
        print(
            f"missing diarization deps ({e}). Run: "
            "pip install -r python/ml/requirements.txt",
            file=sys.stderr,
        )
        sys.exit(2)

    proc = AutoProcessor.from_pretrained(args.model)
    model = AutoModelForAudioFrameClassification.from_pretrained(args.model)
    sr = proc.feature_extractor.sampling_rate

    audio = load_audio(args.wav, sampling_rate=sr)
    inputs = proc(audio, sampling_rate=sr)
    inputs = {k: v for k, v in inputs.items() if hasattr(v, "to")}
    with torch.inference_mode():
        logits = model(**inputs).logits
    segments = proc.extract_speaker_dict(logits, inputs.get("attention_mask"))[0]

    os.makedirs(os.path.dirname(os.path.abspath(args.out)), exist_ok=True)
    with open(args.out, "w") as f:
        for s in segments:
            f.write(
                json.dumps(
                    {
                        "start": round(float(s["Start"]), 3),
                        "end": round(float(s["End"]), 3),
                        "speaker": f"speaker_{s['Speaker']}",
                    }
                )
                + "\n"
            )
    print(f"wrote {len(segments)} diarization turns -> {args.out}")


if __name__ == "__main__":
    main()
