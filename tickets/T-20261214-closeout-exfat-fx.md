kind: ticket
status: active      # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch: fix/closeout-exfat-fx
parent:
blocked-by:

# Close-out: exFAT state dir, fx-form policy, drop Ollama

## Context
Three loose ends after the audit remediation and the December roadmap batch:

- The exFAT lock fallback keeps working, but the later owner-only state dir
  hardening (`create_private_dir`) returns `set_permissions` errors. A
  filesystem that rejects chmod (exFAT/SMB on Linux; some mounts on macOS)
  would fail before `place_lock` runs. The drive is mounted again to verify.
- F11.2/F11.3 stayed deferred: at 60×18 the open fx form hides a track row and
  at 40×8 the form itself is clipped. Policy chosen: **form wins**; fields
  outrank a track row, and at very short heights the form's hints drop before
  a field does.
- Ollama was dropped as a direction; four doc references still name it, and
  PLAN's "Next up" should point at the settled text-tool ticket.
- The external audit ledger still marks fixed findings `open`.

## Acceptance
- [x] `create_private_dir` treats `Unsupported`/`PermissionDenied` chmod as
      best-effort; a real exFAT v27 copy acquires `serve.lock` under `nile
      edit`, a second session refuses, quit removes the lock, and the 12
      sequences load.
- [x] AGENTS records the form-wins exception; at 40×8 the crop form shows all
      four fields, and timeline/bottom panels never overflow.
- [x] README/PLAN/docs no longer mention a local Ollama transport; PLAN's
      "Next up" is the text tool (`T-20261210-text-tool`).
- [x] `~/.local/state/nile/review-post2/state.md` marks every finding fixed,
      with F03.2 refuted and F15.3 deferred and a remediation note.
- [x] The macOS gate blocker `scripts/complexity-budget.sh --self-test` uses a
      portable trim instead of GNU `sed -i`.
- [ ] Focused tests; full gate on the branch and again on `main` after merge.
