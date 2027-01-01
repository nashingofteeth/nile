kind: todo
status: proposed
area: transitions
branch:
parent:
blocked-by:

# Settle the abstraction boundary between edit/ and action/run/linked/

## Context
Single-track edit operations live in `crates/nle-core/src/edit/`, while linked
A/V and multi-cam orchestration lives higher up in
`crates/nle-core/src/action/run/linked/` (~3,500 LOC across `linked.rs` and
`linked/*.rs`).

Currently the boundary leaks in both directions:
- `Clip.link` already appears in 7 files inside `edit/`
  (`transitions.rs:227`, `split.rs:40`, `paste.rs:592,789`, `insert.rs:291,533`,
  `gap.rs:274`, `util.rs:225`, `clamp.rs:697`).
- Conversely, `action/run/linked/speed_audio.rs` has to reverse-engineer what
  `edit::set_speed_on` did by cloning `Project`, running the single-track edit,
  and diffing pre/post transition geometries (`semantic_transitions`).
- Public `nle_core::edit::*` functions (`add_transition_on`, `set_speed_on`,
  `trim_at_on`, etc.) silently bypass link-group alignment if called outside
  `run_action`.

## Acceptance
- [ ] Written architectural decision (and follow-up implementation ticket if
      refactoring) choosing between:
      1. Keeping `edit::*` as `pub(crate)` low-level single-track primitives
         with `Action` / `run_action` as the sole public editing entry point, or
      2. Moving linked planning down into `crates/nle-core/src/edit/linked/` so
         `edit` itself preserves link-group semantics and `action/run/` stays a
         thin catalog dispatcher.

## Plan
- Audit external crate callers (`nle-cli`, `nle-protocol`, `nle-expert-kit`,
  `experts/*`) to see which `nle_core::edit::*` functions are actually called
  outside `nle-core` and tests.
- Choose the cleaner boundary based on caller surface and document the contract
  in `crates/nle-core/src/edit/mod.rs` and `AGENTS.md` (with approval if rules
  change).

## Outcome
