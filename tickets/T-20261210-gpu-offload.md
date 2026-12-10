kind: todo
status: proposed
area: mpv-ffmpeg
branch:
parent:
blocked-by:

# Offload part of nile to the GPU

## Context
Decode is delegated to mpv/ffmpeg and hardware encode tails exist; the note
asks which nile-side work (sampling, crop analysis, graph prep) can move to the
GPU without adding a runtime dependency. Measure before changing the CPU path.

## Acceptance
- [ ] A candidate list with measured costs, and one offload behind the existing
  CPU fallback.
