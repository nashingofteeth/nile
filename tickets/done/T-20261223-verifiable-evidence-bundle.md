kind: ticket
status: done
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

- [x] `intent.preview` returns the existing outcome/diff/warnings plus an
      optional pure `EvidenceBundle` in `Preview` (action preview stays
      unchanged/omitted).
- [x] Bundle carries intent provenance (`intent`, `expert`,
      `expert_version`, `actor`, `base_revision`, `created`), a structured
      diff (changed/added/removed sequences, per-track added/removed/changed
      clip ids, before/after duration delta, playhead/anchor consequences),
      evaluated expectation verdicts from the existing `expect` checks
      (`pass`/`fail`/`unverifiable`), and bounded refs: up to 8 timestamped
      stills, one optional contact-sheet window, bounded audio summaries, and
      projected report refs.
- [x] Preview evaluates against the live project with the project analysis
      stores; stale `base_revision` proposals refuse cleanly (preview and
      CLI) before simulating.
- [x] `nile intent preview ID [--json]` shows diff, expectation verdicts,
      bounded evidence refs and provenance without writing the project; help
      and README/docs updated.
- [x] Core pure tests + CLI/wire tests cover bundle shape, bounded refs,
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

## Outcome

Stage 0 landed with `intent.preview` as the one preview surface: `PreviewOutcome`
and the additive `Preview.evidence` field now carry a pure `nle-core` bundle
(`EvidenceBundle`: server-built provenance, per-sequence/track clip diffs
including `sync_changed`, exact signed duration delta, playhead/anchor
consequence, existing-check `pass`/`fail`/`unverifiable` verdicts, and bounded
refs — ≤8 timestamped stills, one contact-sheet window, ≤2 audio summaries and
≤2 projected reports). Rendering stays behind ffmpeg; core only plans report
positions and evaluates `evaluate_with` with the project `AnalysisStores`.
`nile intent preview ID [--json]` prints the bundle without writing, and both
the server (`-32001` naming intent/expected/actual) and direct CLI refuse stale
bases before simulating. The CLI/JSON playhead uses the hypothetical post-plan
sequence fps, and preview expectations record the intent actor so provenance
matches apply.

Commits: `1b5eed6c` (core model/report + pure tests), `43e68f0c` (protocol,
serve/session, CLI, wire/CLI tests, parity help), `2b811bd8` (docs),
`60a45464` (review fixes F01.1–F05.1 + guards).

Gate: branch `4628 passed, 0 failed, 0 ignored` (3694 default + 934 headless),
all budgets/standards/docs/clippy/rustdoc/release/demo green; local
`shellcheck` skipped (CI runs it). Review clean after `60a45464` (5 findings
fixed and re-verified). Not done/deferred: actual frame rendering and audio
waveforms remain later stages; `EvidenceDiff` and `ProjectDiff` stay separate
for now. Next decision: plan the Stage 1 review-queue ticket.
