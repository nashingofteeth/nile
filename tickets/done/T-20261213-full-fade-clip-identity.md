kind: ticket
status: done
area: transitions
branch: feat/full-fade-clip-identity
parent:
blocked-by:

# Keep clip identity on a full-fade transition span

## Context

A full-clip fade against black replaces the clip segment with a
transition-only span (`docs/pitfalls/transitions.md`). The transition owns the
whole source span and its effects, the timeline length is unchanged, and no
clip segment remains. The material is safe, but the clip id disappears: an
effect edit addressed by that id refuses, a clip-relative annotation drops
with a warning, and `dd` recreates the side with a fresh id. Agents and the
TUI address clips by id, so a full fade turns a live target into a dead one.

Decide whether the span carries its owning clip id so id-addressed reads,
effects and annotations keep working, without restoring a duplicate clip
segment.

## Acceptance

- [x] The chosen shape is recorded: an optional owner id on
      `TransitionSource::Clip` (project bump) or a stable span lookup; a
      second clip segment is not introduced.
- [x] An effect edit keyed by the consumed clip id reaches the fade side and
      undoes as one entry; a clip-relative annotation survives the fade
      instead of dropping.
- [x] `dd` on the span restores a clip under the same addressing contract, or
      the ticket records why a fresh id is still required.
- [x] Project and history versions bump together: `Atom::Transition` in
      `edit/history/change.rs` carries the owner, an old sidecar is refused,
      and undo preserves it.
- [x] `crates/nle-core/src/edit/tests/` covers add-fade → effect/annotation →
      delete; a `hostile_*` test covers a stale or deleted owner id; the
      sidecar test pins the version refusal.

## Plan

- Prefer `owner: Option<u32>` on `TransitionSource::Clip`: the owner travels
  with serialization and undo, and `None` states an ordinary blend side.
- Retire the consumed id in the sequence's id space so a later clip cannot
  reuse it while the span lives.
- Bump `PROJECT_VERSION`/`HISTORY_VERSION` together; explicit `nile project
  migrate` gives old full-fade spans fresh owner ids. Old files and sidecars
  refuse, per the compatibility rule.
- Teach: identity is part of the model, not an inference from a neighbouring
  segment; `Option` makes "no owner" a legal, visible state.

## Outcome

Implemented on `feat/full-fade-clip-identity`: `TransitionSource::Clip` carries `owner: Option<u32>`, set only when `add_transition` consumes a whole clip against black. `owner` is unique in the sequence segment id space and retired while the span lives (`next_clip_id` includes it); validation/invariants require it for a black-sided consumed span and forbid it on clip-to-clip blends. A full-fade span can sit beside an unrelated live clip; `Transition::is_transition_only` and invariants recognize owned spans there, while `dd` restores the clip with its owner id and the same source, effects and rate.

Effects add/replace/remove/clear and `Target::Clip` resolution reach the owning fade side; keyed effects remain refused on transition sides. Annotation validation, resolution and positioning resolve owner spans, so clip-relative notes survive the fade. Range paste/insert remints transition owner ids and reserves them against split allocation; pasted single transitions remint defensively. The restore path uses the owner id without eagerly calling `next_clip_id`. Migrating v31 project files assigns fresh owner ids to old transition-only spans because v31 never stored the consumed id; v31 files and pre-v35 sidecars are refused unless explicitly migrated/reset.

Decisions: `owner` is `None` on ordinary blend sides and serialized only when present (`skip_serializing_if`); `PROJECT_VERSION` v32 and `HISTORY_VERSION` v35 carry it. `nile project migrate` accepts v25/v26/v28/v29/v30/v31. AGENTS.md's compatibility line was updated to v32/v35 with approval.

Tests: core `fade_trim` covers add-fade → effect → annotation → `dd` → undo, static effect operations, full fade beside another clip in both orientations, same-id restore at the id ceiling, and same-id delete; `edit/tests/history/sidecar.rs` pins v34 refusal and owner survival through sidecar redo; `project/tests/validate.rs` pins missing/zero/reserved/duplicate/ordinary-side owners and id retirement; `project/tests/io.rs` pins v31 refusal; CLI `behaviour_edit` proves the note/effect/undo path, `hostile_edit` proves a lifted span's stale owner refuses, and `cmd/project/migrate.rs` pins the v31 fresh-owner rewrite. Review findings fixed: (F01.1) owned spans beside another clip, (F02.1) range-paste owner remint, (F03.1) restore at the id ceiling, (F04.1) restore doc comment, (F05.1) ticket close, (F06.1) AGENTS version bump approved, plus the F07.1 unchanged-effect message nit. Parity help/wire snapshots and version prose updated.

Verification: `CHECK_SKIP_INSTALL=1 ./scripts/check.sh` passed all budgets/standards/docs/version/ticket checks, 17 visual sidecar tests, 47 scripts tests, clippy default+headless, rustdoc, **4,273 tests** (3,414 default + 859 headless; 0 failed/ignored), release build and demo. Local shellcheck is unavailable and skipped; CI runs it strictly.

Deferred leads: `delete --clip N`/`speed`/`trim`/`yank` by a full-fade owner id still return `ClipNotFound` (positional `dd` restores; effects/annotations resolve by id); `REGISTER_VERSION` was not bumped for the optional owner field; keyed effects remain disallowed on transition sides.
