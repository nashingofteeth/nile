kind: ticket
status: active
area: tooling
branch: feat/clip-judge-sheet-policy
parent:
blocked-by:

# Improve live judge prompt and sheet-density policy

## Context

The first-draft review found the live visual judge prompt treated the contact
sheet like continuous video and forced a dense fixed cut count
(`ceil(duration/8)` spans), while never stating how far apart its still
samples are. On sparse sheets the model could infer motion between columns or
split inside an unsupported interval; on long Amaranth clips it produced
rapid A-B-A switches instead of holding continuous phrases.

## Acceptance

- [ ] `judge_prompt` computes sheet sampling spacing/density (`dense`,
  `moderate`, `sparse`) and states the still-sample policy explicitly: the
  sheet is not video, do not infer unseen motion between columns, and sparse
  sheets prefer longer holds anchored on transcript phrase boundaries.
- [ ] The prompt adds cut hygiene: cut at transcript phrase boundaries or a
  visible change between adjacent columns, hold a camera through a continuous
  phrase, keep spans at least 2 s unless the beat is genuinely shorter, and
  avoid rapid A-B-A flapping. The forced multicam span floor uses 10 s beats
  rather than 8 s (still at least two spans, and only when multiple cameras
  are judged).
- [ ] Unit tests pin density classification/wording, the 2 s/phrase policy,
  the revised long-clip span floor and existing column times; docs describe
  the policy and density guidance. Focused tests and full `scripts/check.sh`
  pass.

## Plan

1. Add a small `SheetDensity` helper in `judge_live.rs` (spacing thresholds
   and prompt wording) without changing the default CLI columns contract.
2. Extend `judge_prompt` with the density sentence, cut policy and revised
   `min_spans`; keep exact column-time substring and existing policies.
3. Add focused tests (splitting to a capped test file only if needed) and
   update `docs/experts/clip.md` within its line budget.
4. Run focused tests, full gate, review and merge.

## Outcome

Pending.
