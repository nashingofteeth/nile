kind: todo
status: proposed
area: sequences
branch:
parent:
blocked-by:

# Nested sequences

## Context
A sequence is a set of segment tracks; a sequence cannot appear as a segment of
another, and OTIO nested tracks are skipped with a warning. This is a model
change (id space, clamping, undo), not a UI toggle.

## Acceptance
- [ ] Nesting is representable and clamped; undo/history covers a nested edit.
- [ ] OTIO maps nested tracks or refuses them with a deliberate warning.
