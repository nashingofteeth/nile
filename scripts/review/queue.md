# nile audit queue

The slices an audit run works through, one per subagent. `/audit` freezes this
file into the run's state directory on the first turn, so editing it never
changes a run already in progress — start a fresh `REVIEW_HOME` after a
milestone to pick up the new wording.

Each slice is an **area to check**, not a list of known bugs. Keep the "Done
when" line: that is how a subagent knows it has finished. The report contract
lives in `.opencode/agents/nile-audit-review.md`.

`Before touching` names the `docs/pitfalls/` note the slice must read first;
`AGENTS.md` holds the invariants every slice checks against.

### S00 baseline

Record `git rev-parse --short HEAD`, run the fast loop (`cargo test -p
nle-core`) and the full gate once as `CHECK_SKIP_INSTALL=1 scripts/check.sh`
(the review worktree must not install over the host's `nile`/`nle`), and note
the wall time, any failure, and the per-battery test counts. A red baseline means later
findings are measured against a known-bad tree.
Before touching: —
Done when: `state.md` has the hash, the gate verdict, and the counts.

### S01 invariant sweep

Start from the enforced `AGENTS.*` rules in `docs/standards.toml` and the
`AGENTS.md` sections ("Model invariants", "Editing and TUI conventions").
Inspect each cited `enforced_by` guard and grep for the **bypass** rather than
the implementation: `video_track()` outside the action wrappers, `edit::` calls
from `nle-cli`, raw `serde_json` project writes, `speed` arithmetic outside
`checked_source_span`/`checked_source_edge`/`source_at`/`timeline_offset_of`,
`Change::Tracks` outside
`History`, `hints_for` strings elsewhere, `.clamp(` on frames instead of
`last_frame`. Missing or weak guards are findings.
Done when: every sampled rule has a clean line naming its guard or a finding.

### S02 project/document persistence

`project/`, `document/`, `state.rs`: version bump and refusal path,
save-time clamp over every sequence, playhead clamp to `last_frame`,
`.nile/<stem>/` layout, legacy sidecar copy-in, TUI foreign-change refusal.
Look for a rejected file that is still half-read (mutation before the error).
Done when: each write path is traced caller → bytes.

### S03 trim, gaps, GapHead

`edit/trim/`, `edit/clip/`, `edit/tests/trim.rs`: `e`/`E`/`i`/`I`/`o`/`O`/
`[`/`]` agreement on a leading gap, `target::route_at` edge semantics
(an edge trim addresses the segment ending/starting at the raw position; a
clip clamps to one frame and is never deleted, a gap/transition at its own
edge is consumed only by the positional form), extend-mode neighbour growth,
append-at-end as one gap, ripple vs overwrite direction. Build the
adversarial timeline (leading gap + adjacent gap + shared cut) instead of
only reading.
Before touching: `docs/pitfalls/playhead.md`
Done when: the two-neighbour shared-cut case is exercised and matches the doc.

### S04 history and undo

`edit/history/`, `Document`'s history pairing: re-baselining only in
`init`/`import-*`/`detect-edits`, both stacks persisted, `Change::Tracks`
exact-equality verify, clamp after every batch, undo of a whole-track change,
undo across a sequence switch. Hunt for an action that mutates without
recording (apply vs run split) and a no-op that records anyway.
Done when: every `Change` variant has an inverse test or a finding.

### S05 transitions and blends

`edit/transitions.rs`, blend tests: trimming beside or through a blend moves the
blend, never a gap; a retime scales each side's span, not its rate; blend sides
stay contiguous at the neighbour's rate; deleting a side restores the
survivor's borrowed handle; a length-changing master edit skips a boundary with
a notice.
Before touching: `docs/pitfalls/transitions.md`
Done when: the delete-a-side matrix (left/right/both, with and without ripple)
is enumerated.

### S06 speed and the source boundary

`edit/speed.rs`, `time.rs`, and every `/ speed` or `* speed` outside
`source_time`/`checked_source_span`/`checked_source_edge`/`source_at`/`timeline_offset_of`. Check percentage
parsing (100 = normal), always-ripple, proxy for non-1×, EDL export refusal.
Done when: every speed read/write crosses a named helper.

### S07 action catalog integrity

`action/mod.rs`, `action/parse/`, the action tests, protocol wire tests: the
new-variant checklist (`slot`, both parity tests, wire sample, `SLOTS` guard),
the `:cmd` grammar identical to CLI flags, `--at`/`--track`/`--clip` defaults,
range-register refusal for a plain `p`.
Done when: a hypothetical new action is walked through every gate that would
fail.

### S08 ffmpeg graph and process safety

`nle-ffmpeg/src/*`: no shell, `--` before positional paths, escaping for odd
paths (`:`, `'`, `[`, `,`, `\`), padding of every track to the timeline length,
overlay order bottom → top with `black@0.0`/`yuva420p` upper gaps, `amix` and
muted drop-out, and the byte-identical single-track concat path.
Before touching: `docs/pitfalls/mpv-ffmpeg.md`
Done when: the escaping audit has a concrete adversarial filename and a real
render.

### S09 protocol and serve

`nle-protocol/src/*`, `serve/`, `tests/serve_*.rs`: JSON-RPC error codes,
client timeouts, socket isolation and permissions, the one-session invariant,
catalog/schema drift, no project I/O or process spawning in the protocol crate,
and `Call`/`Reply` pairing exhaustiveness.
Before touching: `docs/pitfalls/protocol.md`
Done when: a malformed or partial frame cannot wedge the server.

### S10 monitor, composite and proxy cache

`preview/`, `proxy/`, `mpv.rs`, `composite_segments`: the active track does
not reload the monitor; black only where every track is a gap; audible-mix
spans use the export graph; the proxy cache key covers every input that changes
the output (effects, retime, crop window, picture size); a stale cache after an
edit.
Before touching: `docs/pitfalls/mpv-ffmpeg.md`
Done when: the cache key is diffed against the full input set.

### S11 TUI render, keys, hints

`tui/panels/timeline/mod.rs`, `panel_heights`, `marker_col` as the only quantizer,
`hints_for` as the only hint source, `FakeMpv` routing, digits as counts (`3l`),
`edit --dump`-backed render tests. Check one narrow (60×18) and one wide
terminal, plus the count-vs-track-key conflict.
Done when: both geometries and the key conflict have a verdict.

### S12 playhead audit

`docs/pitfalls/playhead.md` rule by rule: no-op must not move it, media-frame
following, extend lands on the edge, undo/redo restore the pre-edit position,
deletes keep the offset or land on the seam, clamp to `last_frame` never `end`,
track/pool changes leave it put.
Before touching: `docs/pitfalls/playhead.md`
Done when: every rule names the test that guards it, or a finding.

### S13 test-coverage gaps

`tests/hostile_*.rs`, `tests/behaviour_*.rs`, `tests/fixtures.rs`, `tests/common`:
propose missing garbage classes (non-UTF8 argv, 0-byte media, absurd fps, a
duration under one frame, id collisions across tracks, negative or overflowing
frame fields, symlinked project dirs) plus a same-flag → `Action` parity sweep
across the CLI parser and the catalog parser. Watch for fixtures where id ==
index hiding an id-vs-index bug. Run `./scripts/standards.sh --report` and
check every unenforced rule is cited on an open ticket (or flag it as unowned);
sample enforced rules by prefix and verify their `enforced_by` guards actually
exercise the statement rather than merely exist.
Done when: a ranked list of at most six concrete cases, each with argv, and the
registry report is clean of unowned or done-ticket gaps and weak guards.

### S14 docs drift

Claim by claim: `README.md`, `docs/pitfalls/*`, then `PLAN.md` status rows and
version numbers against the code. Report only. Prefer deleting a stale rule to
rewording it. `PLAN.md` and `AGENTS.md` changes need the user's approval.
Done when: each doc has a verdict (holds / stale / needs-guard-test).

### S15 panic and unwrap audit

Non-test `.rs` only: `unwrap`/`expect`/`panic!`/`as usize` on user input,
`chars[cur..o]` slices, index arithmetic on frame counts, rational division by
zero (`fps == 0`, `speed == 0`). Rank by reachability from argv.
Done when: the reachable set is listed with a repro or "guard exists at <site>".

### S16 text titles and drawtext

`Segment::Text`, `TextStyle`, `crates/nle-core/src/timeline/text.rs`,
`crates/nle-ffmpeg/src/graph` text lowering, preview proxy/composite and
trim/delete/yank/undo integration. Check typed style validation, sub-frame and
audio-track refusals, control-char/limits, textfile/placeholder escaping (never
user text in the filter graph), missing-font refusal, transparency/opaque
background overlay and byte-identical concat when no text. Exercise a CLI/TUI
smoke with quotes/newlines/unicode and verify monitor/export agree.
Before touching: `docs/pitfalls/text.md`
Done when: each text invariant names its guard/test or a finding.

### S17 keyed effects, geometry and CV checks

`Effect::at`, `Effect::geometry`, `crates/nle-core/src/timeline/effects.rs`,
`crates/nle-core/src/timeline/crop.rs`, `crates/nle-ffmpeg/src/graph/effects.rs`,
`crates/nle-core/src/report.rs` and `expect` checks. Check every effect kind's
optional keyframes/origin validation, `at` clip-relative interpolation after
speed, retime re-mapping, canvas-space crop stack/fit resolution, render pass
densification bounds and source→grid CV mapping (never sample a composite/baked
blend). Run keyed crop/scale/offset and `cover` expectation reproductions.
Before touching: `docs/pitfalls/crop-keyframes.md`, `docs/pitfalls/render-report.md`
Done when: keyed geometry, render and CV resolution each have evidence or a finding.

### S18 interchange: ATEM, OTIO, EDL and detection

`crates/nle-core/src/atem.rs`, `crates/nle-core/src/atem/`,
`crates/nle-core/src/otio.rs`, `crates/nle-core/src/otio_export/`,
`crates/nle-cli/src/cmd/import/atem/mod.rs`, `otio_import.rs`,
`docs/pitfalls/edl.md` and `detect-edits.md`. Check parser refusals and timecode
offsets, ATEM source grouping/DVE overlay composition, OTIO mappings and lossy
warnings, export bake/atomicity, path escaping and `--append` history
re-baseline.
Before touching: `docs/pitfalls/atem.md`, `docs/pitfalls/otio.md`
Done when: each import/export path has a concrete repro/guard or a finding.

### S19 experts, intents and runs

`docs/experts.md`, `crates/nle-expert-kit`, `crates/nle-core/src/intent/`,
`crates/nle-cli/src/serve/intents.rs`, `crates/nle-cli/src/mcp` and
`crates/nle-cli/tests/serve_intent.rs`. Check manifest capability/protocol
refusal, client ownership vs expert state, one sequence undo batch, CAS stale
intent reply, `--propose-only`, provenance/Agent actor, run ledger and local
approve/skip/reject staying out of MCP; experts never render or submit jobs.
Before touching: `docs/pitfalls/intents.md`
Done when: each protocol/run boundary has evidence or a finding.

### S20 durable jobs and batches

`crates/nle-core/src/jobs/`, `crates/nle-cli/src/serve/jobs.rs`,
`crates/nle-cli/src/jobs/`, `docs/pitfalls/protocol.md` job records,
`crates/nle-cli/tests/serve_jobs.rs` and `job_batch_cli.rs`. Check record
schema/version refusal, batch grouping/filter/cancel races, terminal-only
cleanup, temp sweep, CAS submit and failed-job cleanup leaving no partial
output. Run a real/fake-socket batch repro.
Before touching: `docs/pitfalls/protocol.md`
Done when: job record, queue, cleanup and CLI paths have evidence or a finding.

### S21 standards registry and boundary guards

`docs/standards.toml`, `scripts/standards.sh`, `scripts/standards-boundaries.sh`,
`scripts/doc-budget.sh`, `crates/nle-core/src/project/invariants.rs` and
`scripts/tests/`. Run the self-tests and `./scripts/standards.sh --report`;
sample enforced rules by prefix and verify their `enforced_by` tests actually
fail when the guarded behavior is broken (not just exist). Check crate purity,
expert/nile boundaries, frozen dependencies, ffmpeg/mpv argv, doc budgets and
invariant verifier coverage.
Done when: each guard family has a verdict, every open-ticket group is valid and
weak/missing guards are findings.
