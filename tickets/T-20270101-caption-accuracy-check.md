kind: ticket
status: proposed
area: analysis
branch:
parent:
blocked-by: T-20270101-subtitle-track-srt-vtt

# Caption accuracy expectation check

## Context
The verifiable edit loop already covers CV expectation checks over frames,
blends, mattes and audio RMS/peak, and transcripts carry word timings. Once
captions exist (`T-20270101-subtitle-track-srt-vtt`), a rendered deliverable
should be checkable for caption timing/text presence the same way, instead of
trusting the subtitle sidecar blindly.

## Acceptance
- [ ] A new expectation kind compares exported caption cues against the
      recorded transcript/words for a clip or sequence range: cue timing offset
      within a configured tolerance and text similarity (exact or normalized
      edit-distance threshold), reporting measured values and verdicts in the
      existing expectation/evidence shape.
- [ ] Unverifiable cases are explicit: missing transcript, missing/unsupported
      captions, burned-in-only output without OCR, or out-of-range cues return
      `Unverifiable` with a reason, never pass silently or panic.
- [ ] `clipgen`/certification (or the chart-builder/checker entry point)
      consumes the kind without reading manifests from nile (experts stay
      protocol clients; boundaries guard stays green).
- [ ] Tests: pure checker unit tests (tolerance edges, normalized text,
      unicode/punctuation, missing data), evidence/verdict serialization tests,
      and an end-to-end behaviour test over the fixture captions; docs in
      `docs/pitfalls/analysis.md` and `docs/pitfalls/intents.md` updated.

## Plan
- Reuse the transcript word clock and the caption cue model; keep the checker
  pure and deterministic (no wall-clock or locale-dependent normalization).
- Decide similarity metric and tolerance defaults conservatively, and record
  them in the expectation so evidence is reproducible.
- Blocked by the caption lane because it defines the cue model and export
  surface this check reads.

## Outcome
