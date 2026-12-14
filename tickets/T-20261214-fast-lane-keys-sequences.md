kind: ticket
status: active      # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch: fast            # local fast lane; harden before merge
parent:
blocked-by:

# Fast lane: sequence switcher + key swaps

## Acceptance
- [ ] Sequences are sorted by name (case-insensitive, id tie-break) in both
      the TUI switcher and `nile sequence ls`.
- [ ] `/` in the switcher opens an incremental search filter (name/id);
      typing filters, Up/Down or j/k? (search keys type), Enter switches,
      Esc clears the search.
- [ ] Digits build a numeric chord in the switcher; Enter switches to that
      sequence id (error notice when absent).
- [ ] Normal mode swaps `m`/`M`: `m` opens/closes marker mode, `M` opens/closes
      the pool (panel close keys follow).
- [ ] Normal mode swaps `{`/`}` with `[`/`]`: `[`/`]` step markers, `{`/`}`
      arm the extend right/left side; inside extend mode `[`/`]` still switch
      sides (not remapped).
- [ ] Hints, README, AGENTS and current pitfalls docs updated; tests cover
      the new keys and search/chord.
- [x] Delivered on the local `fast` branch via `scripts/fast.sh` (installed); harden with `scripts/harden.sh` before `main`.
