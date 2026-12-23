kind: ticket
status: active
area: intents
branch: feat/verifiable-evidence-bundle
parent: T-20261217-verifiable-edit-loop
blocked-by:

# Verifiable edit loop Stage 0: intent preview evidence bundle

## Context

Stage 0 of `T-20261217-verifiable-edit-loop`. Expert proposals currently preview
only the plain action outcome and structural `ProjectDiff`: no detailed clip
diff, no expectation verdicts, no bounded evidence references and no intent
provenance. `intent.preview` is a read that must stay the one preview surface;
rendering/ffmpeg remains outside `nle-core`.

## Acceptance

- [ ] `intent.preview` returns the existing outcome/diff/warnings plus an
      optional pure `EvidenceBundle` in `Preview` (action preview stays
      unchanged/omitted).
- [ ] Bundle carries intent provenance (`intent`, `expert`,
      `expert_version`, `actor`, `base_revision`, `created`), a structured
      diff (changed/added/removed sequences, per-track added/removed/changed
      clip ids, before/after duration delta, playhead/anchor consequences),
      evaluated expectation verdicts from the existing `expect` checks
      (`pass`/`fail`/`unverifiable`), and bounded refs: up to 8 timestamped
      stills, one optional contact-sheet window, bounded audio summaries, and
      projected report refs.
- [ ] Preview evaluates against the live project with the project analysis
      stores; stale `base_revision` proposals refuse cleanly (preview and
      CLI) before simulating.
- [ ] `nile intent preview ID [--json]` shows diff, expectation verdicts,
      bounded evidence refs and provenance without writing the project; help
      and README/docs updated.
- [ ] Core pure tests + CLI/wire tests cover bundle shape, bounded refs,
      stale refusal and no-write behavior; full gate, review and close.

## Plan

- Add pure evidence report types/builder in `nle-core::intent::evidence`,
  reusing `RenderReport`, `evaluate_with`, `ProjectDiff` data and existing
  exact time helpers; keep rendering out of core.
- Extend `Document::preview_intent` internals to expose the hypothetical
  project and new expectations, and extend `PreviewOutcome` with optional
  evidence; compute playhead landing with the shared CLI playhead policy and
  load `AnalysisStores` in `Session`.
- Add `evidence: Option<EvidenceBundle>` to the protocol `Preview` reply
  (serde-default/skip-if-none, additive protocol field), map remote/direct
  session results, add stale-base check to `intent.preview`, and add the CLI
  subcommand + human/JSON output.
- Update docs (`docs/pitfalls/intents.md`, `docs/pitfalls/protocol.md`,
  README/CLI docs as needed), commit in slices, gate, review and close.

## Outcome
