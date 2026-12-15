kind: ticket
status: done
area: docs
branch: docs/audit-drift
parent:
blocked-by:

# Audit docs: refresh stale user/agent wording

## Context

The 2026-12-15 audit found documentation and wording drift across README,
docs/pitfalls, docs/experts, PLAN and AGENTS: marker/remove keys, crop ease,
transition retime key, protocol v5 remnants, proxy cache-key wording and black
file naming, audio-master measurement, per-track sync, ATEM index, expert
manifest example and the AGENTS line count (F01.3, F03.1, F07.1, F09.4,
F10.2/4/5, F14.1–8).

## Acceptance

- [x] README and docs/cli describe marker `Enter`/`e`, no `:remove` verb and
      the CLI `remove` alias; markers.rs module comment matches.
- [x] Crop-keyframes says the TUI toggles ease; transitions cites lowercase
      `r`; PLAN drops the settled per-track sync decision and fixes the
      AGENTS line count; experts example matches experts/clip/expert.json.
- [x] All protocol/sequence/transcribe version phrases name 6; mpv-ffmpeg
      and proxy/key comments describe the cleared audio post, the
      `composite_proxy_with` and black-cache names, and the audio-master
      measurement exception.
- [x] AGENTS adds the ATEM index line and matches the active edge/plan_sync
      rules (requires approval; applied for review).

## Plan

- Markdown/comment-only edits; verify links, paths and doc checks before
  merging.

## Outcome

Commits `dfb7f4d6` plus the review-fix commit on `docs/audit-drift` (ticket
close follows). Review found and this slice fixed the expert acceptance
example, the black-cache fps placeholder names, and two lowercase-`r` prompt
comments. AGENTS.md wording updates are included for explicit approval and
leave AGENTS at its 250-line budget; markdown/comment-only checks (docs-paths,
line-budget, tickets, version-check, diff --check) pass.
