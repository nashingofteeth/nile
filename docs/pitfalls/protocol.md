# Protocol wire contract

Read before touching `crates/nle-protocol`, `crates/nle-cli/src/serve/`, `crates/nle-cli/src/mcp/`, `crates/nile-mcp/src/main.rs`, or the wire catalog. Registry: `PITFALLS.protocol.*`; enabled/guarded rules live in `docs/standards.toml`, open ones are listed by `./scripts/standards.sh --report`. Guards: `scripts/standards-boundaries.sh` (protocol crate purity), `crates/nle-protocol/tests/wire_*.rs`, `crates/nle-cli/tests/serve_*.rs`, `mcp.rs`, `serve_intent.rs`, `crates/nile-mcp/tests/bridge.rs`.

`nle-protocol` is JSON-RPC 2.0 over NDJSON (one object per line, blocking client/server, no async runtime); `nile serve` implements `Handler` on `ServeHandler` wrapping a `Session`, while the crate owns no project I/O, process or socket.

## Catalog

`wire_catalog!` (`crates/nle-protocol/src/catalog.rs`) is the single source for methods/events: add the invocation and a sample to `all_calls()` (the `METHODS.len()` assertion fails until sampled). `hello` reports the protocol version (bump only for breaking changes; additive methods stay at 6), project version, revision, active sequence/depth, methods, connection `client`, `register_owner`/`anchor_owner`, and `read_only` poison reason; these are session state and never leak into `project.show`. Ownership is connection-local: reads/register pastes require the owner; persisted or one-shot CLI registers carry sentinel owner `0`, and a batch may yank before pasting. `anchor_owner` follows every shared-cursor write; `read_only` is save/panic poison only. `nile mcp` is one in-process session with client id `1`; outcomes carry depth. Guard: `crates/nle-protocol/tests/wire_catalog.rs`.

## Actions

`action.preview`/`apply` take an `actions` list; a single action keeps normal semantics through the batch seam (deferred annotation validation), while multi-action batches are atomic (project/histories/register restored on failure), forbid undo/redo, group under `Change::Group`, reverse on undo and replay on redo, and report the last explicit playhead or clamp otherwise. Replies carry `diff`, `warnings`, exact `anchor`, apply `created` ids and `settings_changed`; warnings are omitted when empty. Explicit paste/replace segment ids may be `0` (fresh) or nonzero/unused/unique/not `u32::MAX`; duplicates/reserved are `-32602` with `data.kind` (`duplicate_segment_id`, `invalid_segment`, `clip_not_found`, `segment_not_found`, `blend_no_handle`, `annotation_invalid`, `empty_batch`, `register_owned`, …). Payload validation happens before mutation so hostile payloads leave the session writable; no-op clamp results report `changed: false` and record nothing. `ReplaceRange` swaps `[start,end)` through edit helpers with grid/clamp/sync and one undo entry, refusing overlap with transitions. `AnnotationRetarget` lets a batch repair deferred dangling annotations; nested group undo validates once. `base_revision` is CAS (`-32001` with expected/actual); `from` is an input anchor, never echoed as outcome playhead. `playhead.set` moves the shared cursor without revision; undo/redo alias action apply and ignore `from`. `nile action preview|apply --file` uses the same payload/session/CAS path; a live server emits one project-changed event per accepted call. Guards: `wire_rpc.rs`, `crates/nle-core/src/action/tests/wire.rs`, `action/tests/run/**`.

## History

`history.list {sequence?}` returns one sequence's applied and undone entries (newest first, position restarting per stack), active sequence by default, unknown sequence `-32602`; it is a read with no revision/save/history/event and never switches the edit scope. Guard: `crates/nle-protocol/tests/wire_rpc.rs`, `crates/nle-core/src/document/tests/sequence.rs`.

## Sequences

`sequence.list` returns summaries plus active id; `sequence.use` saves active and emits `sequence.changed` plus `playhead` when the stored cursor differs (session state, no revision bump). `sequence.add`/`derive`/`regenerate`/`preset`/`fit`/`audio`/`audio-source` are CAS model writes with events; add/derive take optional preset/canvas/fit (canvas resolves before spec recording), derive copies snapshot/expectations and records overrides, regenerate refreshes from source with forced-edit gate and fresh annotation copies, preset/inherit adjusts pins, audio/fit/audio-source update settings; summaries carry preset, fit, audio, audio_source, origin summary and manual_edits while specs stay in `project.show`. `sequence.use` stays session-state; actions always target the active sequence (no per-call scope), undo is per active stack. Guards: `crates/nle-cli/tests/behaviour_sequence.rs`, `serve_validation.rs`, `wire_rpc.rs`.

## Media

`media.list` summarizes the shared pool with usage pairs `{sequence, segment}`; `media.add` probes all paths before mutating, stores new files as one undo entry and returns already-pooled paths unchanged without revision bump. Removal is catalog `AssetRm`; directories are owned by CLI/picker. Guards: `crates/nle-protocol/tests/wire_rpc.rs`, `crates/nle-cli/tests/behaviour_project.rs`.

## Annotations

`annotation.list {sequence?}` reads a sequence's annotations; mutations are catalog actions (`annotation_add`, `annotation_add_at`, `annotation_add_sequence`, `annotation_retitle`, `annotation_remove`, `annotation_resolve`), each one undo entry on the active stack. Anchors are source time, clip-relative timeline `{clip,source}`, or absolute sequence point; `annotation.check` is read-only and requires an absolute report path (after `~`), validates report sequence and filters by id (missing/corrupt is `-32602`, unknown id yields no checks). Guards: `wire_rpc.rs`, `crates/nle-cli/tests/behaviour_annotation.rs`.

## Analysis

`analysis.add` stores transcripts (source seconds validated against the asset) as analysis state only; `analysis.detect`/`audio` sample pooled windows and store `a1-…` products; `analysis.run` runs an allowlisted external analyzer with advertised task (`bundled` refused) and stores opaque `external` products; `analysis.list`/`get` read summaries/full records (48 MiB record cap; malformed address `-32602`, corrupt `-32603`). `look.sheet` renders a bounded cached PPM job; `listen.transcript`/`listen.levels` return bounded exact window slices; `expectation.catalog`/`expectation.check` list/evaluate the named standalone checks—all read-only, additive protocol 6 methods. No project save/revision/history/event. The allowlist map is read at server start; requests name keys, never paths. Handler lock is released before sampling/running children so a slow detector cannot block reads; poisoned handlers still serve analysis state. `transcribe` validates/merges exact ranges and absolute paths, returns transcript/turns, writes analysis state only. Guards: `values/tests` in `nle-core`, `crates/nle-protocol/tests/wire_rpc.rs`, `crates/nle-cli/tests/serve_validation.rs`, `behaviour_analysis.rs`.

## Intents

`intent.list`/`get` read store summaries/items without touching project state. `intent.propose` records server-built `Actor::Agent("<expert>/<version>")` and a baseline; approve/skip/reject are optional legacy store transitions with trust-based `by` (Agent refused; human/policy rules apply); `intent.annotate` is human-only store state carrying the 4096-byte `review_note`; propose/approve/skip/reject/annotate never bump revision. `intent.preview` simulates plan/actions/expectations on a clone with the same outcome shape plus an additive optional `evidence` bundle (provenance, per-track clip diff/duration delta/playhead anchor, existing-check verdicts, bounded stills/contact-sheet/audio/report refs; omitted on action previews and older servers), refuses a stale baseline with `-32001` naming expected/actual/intent before simulating; `intent.apply` is the only write, gated by both request and intent baseline CAS (`-32001` naming expected/actual and intent), runs sequence plan then actions/expectations as one undo entry, supports primary+alternate work, and returns created sequences. A store `applied` mark happens after project save; a failure there is the documented residual (warning + project events, intent left pre-apply). MCP exposes no approve/skip/reject/annotate/apply. Guards: `crates/nle-cli/tests/serve_intent.rs`, `wire_intent.rs`.

## Jobs

Job calls manage server-owned durable records (`JobRecord` v2 adds an optional validated `BatchId`; `job.submit` validates/clamps the snapshot and records `batch` when grouped, `job.prune` can restrict its retention plan to one batch, one render at a time, no overwrite/resume of running, terminal-only remove/prune, hidden-temp sweep); `nile job batch` stamps one generated or explicit id on every submit, while `job ls/cancel/prune --batch` list/cancel/prune that group and name it in partial failures/output; events stream to subscribers; MCP exposes read-only `job_list`/`job_get` opening the store without recovery/dispatcher so agent sessions cannot start renders. Guards: `crates/nle-store/src/tests/jobs/`, `crates/nle-cli/src/jobs/tests/**`, `crates/nle-cli/tests/serve_jobs.rs`, `crates/nle-cli/tests/job_batch_cli.rs`, `crates/nle-cli/tests/serve_job_events.rs`, `crates/nle-cli/tests/serve_job_presets.rs`, `crates/nle-protocol/tests/wire_call.rs`.

## Time

Wire times are exact rationals (`"n/d"` strings) or documented seconds at entry points; parse/convert through `nle_core::time` helpers, never floats in model state. Frame-addressed fields are 0-based; CLI flags use 1-based tracks. Guard: `crates/nle-protocol/tests/wire_call.rs`.

## Action vocabulary

The catalog's serde action form is the wire DTO (no parallel request type); `nile action catalog --json` emits canonical samples from `sample_actions()` and `crates/nle-core/src/action/tests/wire.rs` pins every slot. `--at`/`--track`/`--clip` defaults and range p rules live in the shared grammar (`AGENTS.md`, `docs/history.md`, `crates/nle-core/src/action/parse/`). Guards: both action parity tests and CLI grammar tests.

## Events

`project_changed`/`sequence.changed`/`playhead`/job events are emitted after writes, replayed in order for subscribers, and never include private project/session fields; a failed batch or no-op emits no write event except playhead when the cursor moved. Guards: `crates/nle-protocol/tests/wire_event.rs`, `crates/nle-cli/src/serve/events.rs`.

## Transport

Transport is blocking NDJSON with capped line length (`MAX_LINE`; over-cap, invalid UTF-8 and malformed JSON are typed errors/notifications, disconnect semantics tested). Request ids are preserved, notifications have no reply, concurrent readers/writers are bounded by timeouts owned by the transport. Guard: `crates/nle-protocol/tests/wire_transport.rs`, `transport.rs` line-cap unit tests.

## Serve

`nile serve` binds `.nile/<project-id>/session.sock` and takes `serve.lock` before loading/binding so one server owns the project; `--stdio` takes the same lock and `--no-lock` is the explicit pipe/test opt-out. A local TUI takes the lock when not attached; a dead lock is cleared by socket-probe failure plus a PID-liveness check (`ps -p`), not by mtime. Before each call the server adopts foreign writes by project/history stamps (mutations require reload so stale CAS fails; reads keep snapshots; unreadable replacement is an internal error). Poisoned saves/panics latch read-only for mutations while reads continue; recovered mutex still refuses writes, and panicked calls drop queued events. Socket path is `sun_path`-bounded; `timeline.edl` returns 0-based track while CLI is 1-based; stdout is protocol-only. MCP: `nile mcp` shares the in-process handler/CAS/save path, takes lock owner `mcp`, speaks MCP lifecycle JSON-RPC over NDJSON with mapped tools (`project_show`, `sequence_list/use`, `action_preview/apply`, `annotation_list`, `history_list`, read-only jobs), tracks revision from hello/replies/events, and treats tool errors (including stale CAS) as successful `tools/call` with `isError: true`. Guards: `serve_validation.rs`, `mcp.rs`, `session/lock.rs` tests.

## MCP

**MCP split (explicit, two surfaces):** `nile mcp` is the in-process editor adapter over `ServeHandler` (owns `serve.lock` owner `mcp`, writes history as `Agent("nile-mcp-editor")`, exposes `project_show`, `sequence_list/use`, `action_preview/apply`, `annotation_list`, `history_list`, `job_list/get`; actions track `base_revision` CAS and conflicts are `isError: true` with `-32001`); initialize negotiates a supported MCP version, notifications/initialized are ignored, ping/tools_list/tools_call map to wire calls, unknown method `-32601`, malformed JSON `-32700`, invalid params `-32602`, and starting an MCP session cannot dispatch queued jobs. `nile-mcp` is the read-only socket review bridge over `nle-protocol::Client` (never takes `serve.lock`, never opens/writes `nile.json`/`.nile/`, requires review/perception methods in `hello.methods`, exposes only `project_show`, `sequence_list`, `annotation_list`, `history_list`, `intent_list/get/preview`, `look_sheet`, `listen_transcript/levels`, `expectation_catalog/check`; no writer, approval, apply, job or render tools). Tool catalogs are deliberately separate (no shared registry): guards `crates/nle-cli/tests/mcp.rs`, `crates/nle-cli/src/mcp/tools.rs`, `crates/nile-mcp/src/bridge.rs`, `crates/nile-mcp/src/tools.rs` and `crates/nile-mcp/tests/bridge.rs`.

## Tests

Servers and transports are pinned by `crates/nle-cli/tests/{serve_intent,mcp,serve_validation,serve_jobs}.rs`, `crates/nile-mcp/tests/bridge.rs` and `crates/nle-protocol/tests/wire_{call,catalog,rpc,event,transport,intent}.rs`; action wire samples by `crates/nle-core/src/action/tests/wire.rs`. Run focused wire/CLI/MCP tests for protocol changes; full gate covers both feature sets (`tui` default and headless).
