kind: ticket
status: done      # proposed | active | blocked | review | done | dropped
area: tooling            # docs/pitfalls/<area>.md, or tooling | docs
branch:
parent:
blocked-by:

# Fast lane: sequence switcher + key swaps

## Acceptance
- [x] Sequences are sorted by name (case-insensitive, id tie-break) in both
      the TUI switcher and `nile sequence ls`.
- [x] `/` in the switcher opens an incremental search filter (name/id);
      typing filters, Up/Down or j/k? (search keys type), Enter switches,
      Esc clears the search.
- [x] Digits build a numeric chord in the switcher; Enter switches to that
      sequence id (error notice when absent).
- [x] Normal mode swaps `m`/`M`: `m` opens/closes marker mode, `M` opens/closes
      the pool (panel close keys follow).
- [x] Normal mode swaps `{`/`}` with `[`/`]`: `[`/`]` step markers, `{`/`}`
      arm the extend right/left side; inside extend mode `[`/`]` still switch
      sides (not remapped).
- [x] Hints, README, AGENTS and current pitfalls docs updated; tests cover
      the new keys and search/chord.
- [x] Delivered on the local `fast` branch via `scripts/fast.sh` (installed); harden with `scripts/harden.sh` before `main`.

## Outcome

Merged as `30cf2530` (`Merge harden/20261214-1801: fast-lane keybindings,
sequences, settings, crop keyframes`), validated fast tip `8c259b8e`; the
nine fast commits were preserved through the harden batch.

- Sequence rows sort by name (case-insensitive, id tie-break) in the switcher
  and `nile sequence ls`; `/` filters by name/id and digits then Enter switch
  by sequence **id**.
- Normal mode: `m` markers, `M` pool; `]`/`[` step markers, `{`/`}` arm the
  extend sides; extend mode keeps `[`/`]` for side switching.
- `S` opens the active sequence settings panel; the crop-key list/editor
  marks the timeline, edits clip-relative times, keeps normal motions, and
  nudges by frame/second/playhead.
- Hints, README, AGENTS and the pitfalls docs were updated with the tests.

The first closeout (`308992c9`) moved this file to `done/` but left
`status: active`, which broke `tickets.sh check` and the docs job; this
follow-up sets the status and checks the delivered acceptance items.
