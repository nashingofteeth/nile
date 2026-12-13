kind: ticket
status: done          # proposed | active | blocked | review | done | dropped
area: tooling
branch: fix/timeline-nle-alignment

# Adversarial timeline construction against NLE expectations

## Context

The timeline model and the action catalog have grown around specific rules
(base video track is the master sequence, gaps are ordinary segments, trims
consume the segment on their side, transitions borrow handles). Those rules
are documented, but they have not been swept as a set against what established
NLEs (Premiere Pro, Resolve, Final Cut Pro) do for ordinary trim, ripple,
insert/overwrite, slip/slide/roll, gap, transition, speed and multi-track
operations.

This ticket is the read-only probe and the refinement pass. The probe phase
uses parallel subagents on throw-away projects to construct adversarial
timelines and execute actions, then records every mismatch with an exact argv,
pre/post state, the expected NLE behaviour and a severity. Production code
changes only after the findings are consolidated.

## Acceptance

- [x] Four probe reports cover: trim/extend/gaps; insert/overwrite/paste/
      delete/ranges; transitions/speed/effects; multi-track/undo/playhead.
- [x] Every mismatch has an exact reproducible argv, pre/post `show --json`
      state, the expected Premiere/Resolve/FCP behaviour, and a severity.
- [x] Model-specific choices (base-track master sync, no linked A/V pairs,
      transitions as opaque segments) are classified as intentional, a missing
      feature, or a bug — not silently treated as defects.
- [x] The consolidation names the refinements worth doing, each with a test
      shape; no production code changes in the probe phase.
- [x] `PLAN.md`/`docs/pitfalls/*` links are updated only for the rules the
      refinement changes.

## Plan

1. Dispatch four read-only probe agents, each using a private
   `/tmp/opencode/timeline-probe-*` project and the main checkout's
   `target/debug/nile`; they must not edit the repo.
2. Each agent runs its scenario matrix, compares the observed model to the NLE
   convention, and returns a compact table (argv, expected, observed, severity,
   intentional-or-bug).
3. Consolidate the findings here, choose the refinements, and implement them
   on this branch with focused `behaviour_*`/`hostile_*` tests.
4. Run the integration full gate once, update docs/ticket Outcome, merge.

## Outcome

Stage 1 landed on `fix/timeline-nle-alignment` (`a2cc2b91..71353973`):

| Commit | What |
|---|---|
| `a2cc2b91` | Positional trim/delete/yank/extend resolve the segment from the unsnapped `--at`; only the edge is snapped (regressions at 1.9833/1.9834/2.0/2.0166). |
| `06790cde` | A trim clamps a clip to one visible frame at its opposite edge instead of deleting it; gaps/transitions keep their consume rule. AGENTS/README/playhead.md/transitions.md state it. |
| `d1a7a9c0` | Additive `TrimTarget` wire field: `--clip N`/`--seg N` must contain the `--at` edge; CLI/`:cmd`/serve parity and repeat-trim refusals. |
| `71353973` | Range errors name the offending index; split-in-blend says "inside a transition"; non-positive transition length says "must be positive"; the crop-beside-blend check precedes "add a crop first"; CLI `transition --at` joins the undo `from` list. |

Stage-1 review follow-ups: `8f529691` coalesces an insert/paste at the
snapped gap end, `61d53fea` restores the `NoSegment` refusal outside the
timeline and refuses a named `--seg` consume, `10cda419` rejects negative
transition frames in the CLI and `:cmd`, and `826b184b` updates the audit
queue.

Deferred to stage 2 (not touched here): the transition-sync/paste/full-fade/
speed/range-lift refinements, including the probe's B1 (gap insert at a blend's
far edge) and B2 (partial overwrite into a blend injecting black). The
`--seg` addressee is positional: a ripple that shifts the index is caught by the
edge-containment refusal rather than rebased. A trim at a blend's *outer* edge
remains a no-op (it is the neighbour's effective edge), while the blend's own
edges still remove the transition.

Stage 2 landed on `fix/timeline-nle-alignment` (`cb240e7f..1641926d`):

| Commit | What |
|---|---|
| `bb6784a8` | A base-track ripple delete passes the addressed clip/gap span into the sync planner, so a blend that restores the follower's handle no longer misplaces the other-track removal (probe s17/s12b; `--clip` and `D`). |
| `a45d4e71` | A plain delete under a head/tail fade folds the blend's span into the gap instead of shortening the track. |
| `64ca104f` | `PasteRange` re-anchors a blend it lands beside (checked like single paste) and refuses a range starting/ending with a transition; a standalone transition is refused on the ripple path. |
| `5e41b404` | A blend trim requires a clip only on the moved side, so head/tail/gap-side fades trim through instead of `NoClipSide`. |
| `efbce51a` | Gap inserts at a blend's far edge move the blend with the incoming clip (same track and sync); overwrites inside a blend reclaim the surviving handle or refuse naming the blend. Export-pixel checks cover B1/B2. |
| `76f4c30f` | An explicit pasted segment is validated before any model call; a zero-speed clip is a typed `-32602` in preview/apply, and stdio/socket sessions stay writable. |
| `1641926d` | A clamp-dropped batch reports `changed:false` with its warning intact and records no revision, history entry or manual edit. |

Stage-2 review follow-ups (review F02):

| Commit | What |
|---|---|
| `4e7ec4f6` | The sync plan is derived from the clamped base before/after: edge-fade ripple deletes include the disappearing blend span (F02.1), a clamped paste ripples its effective length and a dropped sub-frame paste ripples nothing (F02.2), and a gap absorbed before a blend grows other tracks at its old end, not the raw far edge (F02.4). Paste/range share `plan_sync`. |
| `51e5f75f` | The overwrite paste also refuses a standalone transition, with the same `PasteOrphanTransition` (F02.3). |

Stage-2 recheck (F02.5–F02.8):

| Commit | What |
|---|---|
| `614c89e2` | A gap-side fade delete folds the blend span into the surviving gap, so the sync span stays the clip's visible span (F02.5); the structural growth point wins over the raw far-edge hint (F02.6). AGENTS names `plan_sync`/`next_clip_id` and the `growth_at` doc says it is the fallback (F02.7/F02.8). |
| `ea91981e` | Merged local `main` (T4) into the branch; conflicts in `cmd/mod.rs`, `tests/actions.rs`, `action/parse/transition.rs`, `action/tests/mod.rs` keep both sides (old `to_action` retired, trim targets in the shared grammar, negative transition frames still refused). |

Stage 3 landed on `fix/timeline-nle-alignment` (`f3b135e4..b9dc5a93`):

| Commit | What |
|---|---|
| `f3b135e4` | A full-clip fade against black becomes a transition-only span: the clip segment is replaced by the transition, which owns its whole source span and effects copy. Clip↔clip full overlap and a clip already fading at its far edge still refuse; clip-id addressing for the consumed span is gone. No history bump: the persisted shape is still clip/gap/transition segments. |
| `650654f1` | A retime beside one or more blends shrinks every adjacent blend to one frame when keeping its placed span would starve the clip; both sides scale to the new `dur` at their own rates, outside neighbours reclaim the freed source, and one undo covers it all. A typed `SpeedBlend` naming the blend is returned only when one frame each cannot fit. |
| `31fbc71b` | `DeleteRange` gains an additive `ripple` field defaulting to true (old requests stay Extract); `--lift` (visual `D`, `:delete --from-seg N --to-seg M --lift`) leaves an equal gap, folds boundary gaps, keeps other tracks put, and drops a range blend without rewriting an outside neighbour. |

Stage-3 follow-ups:

| Commit | What |
|---|---|
| `602caee7` | Split the new full-fade/blend/Lift test batteries into `blend_speed`, `clip/lift` and `parse_lift` so no file crossed the 800-code-line cap; pin that an effect edit by a consumed clip id refuses. |
| `ffb73845` | The clip expert's four `DeleteRange` initializers spell `ripple: true`, preserving the Extract it had before the additive field. |
| `b9dc5a93` | Captured the `delete --lift` CLI help and the `delete_range` wire sample. |

Closeout docs: `docs/pitfalls/transitions.md` (full fades, blend retimes, Lift)
and `docs/pitfalls/playhead.md` (a range Lift leaves the offset in the new
gap). The `--seg positional` rule from stage 1 is unchanged.

Remaining deferrals: the `range delete is extract-only` wording was retired
in the stage-3 follow-up AGENTS edit (the range-ops bullet now names Extract
and `--lift`); planner cleanup still waits on the growth hint where a suffix
match cannot name the insertion point (a split inside a clip), with a fully
structural `track_shift` plan shared by every base edit as the cleaner end
state.

### Final closeout

`86a471d2` split the ten branch-grown functions back under the
`complexity-budget.sh` ratchet (39 entries, down from 43), with no behaviour
change. The single integration gate on the merged tree:

- `tests (default)`: **2888 passed**, 0 failed, 0 ignored
- `tests (headless)`: **664 passed**, 0 failed, 0 ignored
- **total: 3552 passed**, plus the release build, install and demo checks
- `cargo fmt`, `complexity-budget`, line budget, docs paths and ticket check green

Residual product decisions are recorded above and filed separately:
`T-20261213-track-shift-plan` (the structural sync planner),
`T-20261213-full-fade-clip-identity` (the transition-only span losing its
clip id), `T-20261213-linked-av-pairs` (explicit link groups and detach) and
`T-20261213-agentic-protocol-hardening` (multi-client state, structured apply
results and error kinds). The base-track master model and the end-aligned
transition model remain deliberate.
