kind: ticket
status: done            # proposed | active | blocked | review | done | dropped
area: sequences
branch: fix/derive-preset-pin               # required for active/review: feat/... or fix/...
parent:
blocked-by:

# Pin a derived sequence's export tier across regeneration

## Context

A derived sequence records its origin as `Derived { from, spec }`.
`sequence derive --preset TIER` writes the tier into `spec.preset`; an
inherited tier is the **absence** of the key, so regeneration can tell "keep
the source tier" from "keep this tier" (`project/sequence.rs:259-276`).

Two paths lose a user's choice:

- A copy derived before `spec.preset` existed has no record of an explicit
  tier. `sequence regenerate` uses
  `target.export_preset = preset.unwrap_or(source.export_preset)`
  (`project/sequence.rs:361`), so the copy follows the source's current tier.
  The choice was never persisted and cannot be inferred — this is the
  "not recoverable" note in `docs/pitfalls/sequences.md`.
- Even for a current copy, `sequence preset` changes
  `Sequence.export_preset` without touching `origin.spec`; the next
  regeneration overwrites that change.

Rendering itself is correct: `nile export` falls back to the sequence tier
only when `--preset` is absent (`cmd/export.rs:201-206`). This ticket is
about the origin record, not the encoder choice.

## Acceptance

- [x] `nile sequence preset ID TIER` on a `Derived` sequence writes
      `origin.derived.spec.preset = TIER` (and keeps
      `Sequence.export_preset` in sync); a `Root` sequence is unchanged.
- [x] `nile sequence preset ID --inherit` removes the pin and restores
      source-tier inheritance; the TUI `:sequence preset` and the wire
      `sequence.preset` expose the same explicit inherit choice.
- [x] `nile sequence regenerate ID --preset TIER` applies the tier and
      records it in the regenerated spec; `--inherit` clears it. The
      existing refuse-manual-edits-without-`--force` rule still applies.
- [x] Tests: derive with/without `--preset` then change the source tier;
      a hand-written legacy spec without `preset` is repaired once with
      `regenerate --preset`; preset pin and inherit round-trip; root
      sequences are unaffected; the setting write stays non-undoable
      (revision/`manual_edits` as today).
- [x] Wire/TUI parity: `sequence.preset` and `sequence.regenerate` cases
      in `nile-protocol`/serve tests; the `:cmd` grammar and
      `COMMAND_HELP` stay in step.
- [x] `docs/pitfalls/sequences.md` replaces "not recoverable" with the
      one-time recovery command and states the ambiguity that remains
      when an explicit tier happened to equal the source tier.

## Plan

- Keep `origin.spec` as JSON: `preset` is already a known key in
  `derive_overrides`, so this needs no project/history bump. The wire
  change is optional-field additive; protocol v5 stays.
- Centralize the origin edit in `Project::set_export_preset` (or a
  `set_derived_preset` helper) so CLI, TUI and serve cannot drift; it
  already returns `changed` for the no-op setting write.
- Add an optional `preset` to `sequence.regenerate` (and the CLI/TUI
  spellings). `Some(tier)` writes the pin and uses it; `None` keeps
  today's inherit behavior; an explicit `inherit` removes the key.
- Do **not** infer an explicit tier from `copy.export_preset !=
  source.export_preset`: a source change would silently freeze an
  inherited tier. Legacy copies get a one-time, user-chosen re-pin.
- The truly ambiguous case (explicit tier equal to the source at derive
  time) cannot be recovered; the user re-pins once and the command
  records it from then on.

## Outcome

Landed on `fix/derive-preset-pin`:

- `9d0c41c4` core: `Project::set_export_preset` pins `spec.preset` on a
  `Derived` sequence, `inherit_export_preset` clears it and follows the
  source, and `regenerate_sequence_with_preset` applies a one-time
  `PresetChoice`. `Document` keeps revision/`manual_edits` and no undo entry;
  a same-tier pin writes the key without reporting a change.
- `3f49a8e2` protocol: `sequence.preset` and `sequence.regenerate` carry an
  optional `preset` plus `inherit` (both omitted when unset); the typed client
  maps them to `PresetChoice`. Protocol stays v5.
- `9134aa9e` front-ends: CLI/TUI `preset --inherit`, `regenerate
  --preset|--inherit`, and the same conflict/refusal in serve; the shared
  `:cmd` tokenizer knows `inherit` is a bare bool.
- This commit: `docs/pitfalls/sequences.md` replaces the "no record" note with
  the one-time `regenerate --preset` recovery and the remaining ambiguity;
  `README.md` mirrors the `--inherit`/`--preset` spellings; ticket moved to
  `tickets/done/`.
- Review follow-up: neutral "has no source sequence" wording (pinned by the
  tests), a case proving Pin/Inherit mutate only `spec.preset` and keep the
  fps/fit overrides, and `docs/pitfalls/protocol.md` now documents the landed
  optional `preset` + `inherit` shapes.

Deviations: `sequence.preset`'s wire `preset` became `Option` (absence is now
legal only with `inherit`) so the inherit call does not carry a dummy tier;
`inherit` was added to `BOOL_FLAGS` so `:sequence ... --inherit` tokenizes like
clap. Root sequences still refuse `--inherit` (`SequenceNotDerived`), and no
tier is inferred from divergence.

Residual risk: a legacy copy whose explicit tier happened to equal the
source's at derive time cannot be distinguished from an inherited one until
the user re-pins it once; nothing in the model can recover that choice. The
live tier and the spec can only be checked through `project.show`, so a client
that caches `SequenceSummary.preset` sees the same immediate value after
`--inherit` (the summary does not expose the pin itself).
