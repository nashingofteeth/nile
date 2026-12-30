kind: ticket
status: done
area: sequences
branch: fix/audit-ui-serve-jobs
parent:
blocked-by:

# Harden UI, serve, expert and job edge cases

## Context
The 2026-12-30 audit found extend notices bypassing `set_message` (S01 F01.3);
`:unlink` accepting a bare positional clip (S07 F07.1); socket writers lacking
a write timeout (S09 F02.2); an 80-column Transcript hint untested (S11
F11.1); one-shot CLI actions not using the playhead anchor (S12 F12.1) and a
TUI idle flush that never fires (S12 F12.2); text-start gap/paste refusals and
silent synced overlay skips (S16 F16.1/F16.2); direct-applied intents labelled
human-approved (S19 F19.1), `ArtifactStore::open` following symlinked roots
(F19.2), rejecting non-actionable intent states (F19.3), and `Run::record_mut`
exposing ledger identity (F19.4); plus orphaned running job records on failed
finish writes (S20 F20.1) and mark-running failures blocking later queued jobs
(F20.2). S09 F03.3 was already fixed in the persistence slice.

## Acceptance
- [x] Extend notices use `set_message`; CLI actions use base-video anchor
      landing; TUI idle flush uses tick-to-tick live cursor changes and holds
      in extend mode.
- [x] `:unlink` refuses a bare positional clip; range-register refusal is
      pinned for plain `p`; defaults cover `add-linked` and `unlink`.
- [x] Socket write timeout closes a stalled reader connection; Transcript
      hint fits 76 columns and is covered by mode hint tests.
- [x] Gap/ripple paste at exact text start inserts before; synced follower
      text split refuses the base edit explicitly before landing.
- [x] Direct-applied intent reports approval not required (CLI/TUI);
      ArtifactStore refuses symlinked roots; reject accepts only Proposed/
      Approved; `Run::record_mut` cannot mutate ledger identity.
- [x] Failed terminal job write stays visible/retried without orphaning the
      running record; mark-running failure continues to the next queued job.
- [x] Guards/docs/PLAN/ticket updated; quick gate passes.

## Plan
- Apply the listed targeted fixes with core/CLI/serve/jobs tests and docs;
  update PLAN/ticket and run quick gate.

## Outcome
- Branch `fix/audit-ui-serve-jobs`, commits `f50dbf83`, `a5afe4f3`, `f4c27aa3`;
  review fixes `0d615e11`, `d2b0ce8c`, `e68339d7`, `6a5546dc`; second-round
  fixes `07b419c5`, `64ba7406`, and this ticket note.
- Implemented all acceptance items; added guards in core actions/parse/text/
  intent, CLI playhead/grammar/backpressure, TUI hints/extend/idle flush,
  expert-kit artifact/run, and job startup tests.
- Review fixes: prune clears the pending-finish overlay so a pruned job is
  not resurrected; submit and cancel treat a pending terminal finish as
  terminal for output ownership; a failed pending-finish retry keeps pending
  and still starts the next queued job; `ArtifactStore::open` refuses
  symlinked ancestors; added the TUI applied-intent approval-label guard; and
  corrected playhead, text-split PLAN wording and paste helper docs.
- Second-round review fixes: pending finishes are keyed by job id so two
  failed terminal writes both stay terminal and retry deterministically;
  ArtifactStore allows contained system symlink ancestors while still
  refusing escaping ancestor links and leaf symlinks.
- Quick gate (`scripts/check.sh --quick`): 4,953 passed, 0 failed, 0 ignored;
  rerun pending after second-round review fixes (primary reruns).
