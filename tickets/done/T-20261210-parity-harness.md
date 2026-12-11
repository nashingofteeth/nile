kind: todo
status: done
area: tooling
branch:
parent:
blocked-by:

# Keep the real-media parity harnesses opt-in

## Context
The real-media parity harnesses are opt-in today. Make that a documented
contract rather than an accident.

## Acceptance
- [x] The docs say which harnesses need real media and how to opt in.
- [x] CI never downloads real media for them.

## Outcome
Documented in `scripts/fixtures/README.md`; the harnesses stay opt-in and
CI downloads only ffmpeg, never shoot media or clipgen.
