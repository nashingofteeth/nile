kind: ticket
status: done        # proposed | active | blocked | review | done | dropped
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
- [x] Focused tests; full gate on the branch and again on `main` after merge.

## Outcome
Merged to `main` as `1189f55d` (`Merge fix/closeout-exfat-fx: exFAT state
dir, fx policy, drop Ollama`); the branch was reviewed and deleted. Full gate
on `main`: 3647 passed / 0 failed (default 2944 + headless 703), release +
demo.

- exFAT: verified on the mounted drive with a migrated v27 copy — `nile edit`
  holds `serve.lock`, a second session refuses by owner, quit removes the
  lock, 12 sequences load. `create_private_dir` only ignores chmod
  `Unsupported`/`PermissionDenied`; the injected test covers both plus a real
  error.
- fx policy: form wins, fields outrank a track row, hints drop before a field;
  AGENTS and the 40×8/70×20/80×15/80×18 render tests pin it.
- Ollama is gone from PLAN/docs/SKILL; PLAN's next-up is `T-20261210-text-tool`.
- The external audit ledger has no `status: open`; F03.2 is refuted and F15.3
  deferred.
- `scripts/complexity-budget.sh --self-test` no longer uses GNU `sed -i`, so
  the macOS gate runs.
