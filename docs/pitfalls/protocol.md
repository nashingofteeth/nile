# Protocol wire contract

`nle-protocol` is JSON-RPC 2.0 over NDJSON: one object per line, a blocking
client/server, no async runtime. `nile serve` implements `Handler` on
`ServeHandler`, which wraps a `Session` and its project; the crate owns no
project I/O, process, or socket.

## Catalog

`hello`, `project.show`, `timeline.edl`, `action.preview`, `action.apply`,
`undo`, `redo`, `history.list`, `sequence.list`, `sequence.use`, `sequence.add`,
`sequence.derive`, `sequence.regenerate`, `sequence.audio`, `sequence.preset`,
`sequence.fit`, `sequence.audio_source`,
`media.list`, `media.add`, `playhead.set`,
`annotation.list`, `annotation.check`, `analysis.add`, `analysis.detect`,
`analysis.audio`, `analysis.run`, `analysis.list`, `analysis.get`,
`transcribe`, `intent.list`, `intent.get`, `intent.propose`, `intent.preview`,
`intent.approve`, `intent.skip`, `intent.reject`, `intent.apply`, `job.submit`,
`job.list`, `job.get`, `job.cancel`, `job.remove`, `job.prune`. The internal
`wire_catalog!` macro
(`crates/nle-protocol/src/catalog.rs`) is the single source: it generates the
enum, `method()`, and `METHODS`/`EVENTS`. Add a
method to the invocation, then a sample to `all_calls()`; the `METHODS.len()`
assertion fails until the sample exists. `hello` reports `PROTOCOL_VERSION`
(bump only for a breaking method, field or unit change; additive methods stay
on the current version and are listed in `hello.methods`), the `nile.json`
version, the model revision, the active sequence's undo depth and id, the
served methods, this connection's `client` id, the `register_owner` and
`anchor_owner` (the last connection to yank / move the shared playhead), and
`read_only` (the poison reason, absent while writable). These are session
state: `project.show` stays the persisted project and carries none of them.
A register read (`Paste` without a segment, or `PasteRange`) from a connection
other than `register_owner` is `-32602` with `data.kind = "register_owned"`;
previews (`action.preview`, `intent.preview`) apply the same check to the
primary and alternate intent actions. A register with no owner (no register
loaded) accepts anyone; a persisted register or a one-shot CLI `yank` is owned
by the reserved sentinel `0` (bus ids start at 1), so every connection must
yank before pasting it. A batch that yanks before it pastes is self-contained
and allowed; a paste after a yank still reads the pre-batch register. `anchor_owner` follows every shared-cursor write:
`playhead.set`, an apply that lands a cursor, `intent.apply`, and a sequence
switch/regenerate that adopts a different stored cursor. `read_only` is the
save/panic reason; it is never in `project.show`. `nile mcp` is one in-process
session with client id `1`. `Outcome` and the flattened
`Preview` also carry `depth`.

## Actions

`action.preview`/`apply` take an `actions` list. A single-element list keeps
the normal action semantics (timeline-mutating actions produce one undo entry,
`Yank`/`YankRange` only change the register, and `Action::Undo`/`Redo` are the
undo operations themselves), but it still goes through the batch seam: final
annotation validation is deferred to the end of the call. A multi-action batch is atomic and one undo
entry: a failure restores the pre-batch snapshot of the project, histories
and register, and undo/redo inside a batch is refused. Both preview and apply
return `diff`, `warnings` and the exact `anchor`; apply additionally returns
`created`; see below. The batch
plays back on undo in reverse and redo in order (`Change::Group`). Its final
playhead is the last action's explicit position, else the cursor is clamped;
the single-action media reanchor does not apply to a batch. A batch's `desc`
is `batch: <child> · <child>…`, so clients can identify it without parsing
each child.

`action.preview` and `action.apply` return the outcome fields plus `diff`,
`warnings` and the exact anchor they used; apply also names the segment ids it
created. `settings_changed` covers the sequence's name, fps, video, audio post,
fit, audio source and export preset. The diff shape is:

```text
diff = {
  sequences: [{
    id, settings_changed,
    tracks_added: [index], tracks_removed: [index],
    tracks: [{ index, before_segments, after_segments,
               segments_changed, kind_changed, muted_changed }]
  }],
  sequences_added: [id], sequences_removed: [id],
  assets_added: [asset id], assets_removed: [asset id], assets_changed: [asset id],
  annotations_added: [annotation id], annotations_removed: [annotation id],
  annotations_changed: [annotation id]
}
```

`warnings` is omitted from the JSON when empty and otherwise carries the
clamp notes the real apply would produce (for example, an out-point pulled
back to the media end). `created` lists the active sequence's new clip and
transition ids in timeline order (a ripple paste's split half is included);
`anchor` is the exact rational `from`, or the stored playhead when absent, so
an agent can attribute the edit without guessing. An explicit
`Paste.segment` or `ReplaceRange.segments` payload may carry `"id": 0` (the
project assigns a fresh id) or a nonzero id: a nonzero clip/transition/text
id is accepted when it is unused in the active sequence (across all tracks),
unique within the payload, and not the reserved `u32::MAX`; a duplicate or
reserved id is `-32602` with `data.kind = "duplicate_segment_id"` or
`"invalid_segment"`. Explicit ids advance the id cursor, so a later
auto-assigned segment cannot collide, and the same batch can target the new
clip by its explicit id (`AddEffect`, a later `ReplaceRange`, …). Register and
range pastes keep allocating fresh ids. A batch that the clamp reduces to the
pre-edit project reports `changed: false` and records no revision, history
entry or manual edit; its warnings still describe what was dropped. An
explicit `Paste.segment` and `ReplaceRange.segments` (and a persisted range)
is validated before any model call — positive speed, representable duration,
positive gap/transition lengths, pooled assets of the track's kind, valid
effect parameters/keyframes and one effect per kind — so a hostile payload is
`-32602` and leaves the session writable. Every `-32602` carries `data.kind`
for machine dispatch (`clip_not_found`, `segment_not_found`,
`blend_no_handle`, `duplicate_segment_id`, `annotation_invalid`,
`empty_batch`, `register_owned`, …; `invalid_params` is the decode default).
The reply fields are additive; v6 kept the same shape while the catalog gained
`replace_range` and `annotation_retarget`.

`ReplaceRange { track, start, end, segments }` swaps `[start, end)` for
explicit clips/gaps/text/transitions through the normal edit helpers: the
frame grid applies, source tails clamp to the media, a surviving clip keeps
its id, sync tracks ripple with the base edit (and sync-off tracks stay
local), and the result is one undo entry with the playhead at `start`. A
range that overlaps an existing transition is refused (`Transition`) before
mutation instead of dropping its borrowed handles; split pieces reserve any
explicit payload ids first. A failed batch is atomic — the project, histories
and register are restored.

`AnnotationRetarget { id, anchor }` is a catalog action for repairing a
timeline anchor after a destructive edit. Inside `action.apply`/`preview`
(including a single-element `actions` list), annotation dropping is deferred
until the batch ends: a dangling anchor is refused atomically with
`annotation #{id}: clip #{clip} has no media at {time}` (or `not found in
sequence ... (source {time})`) unless a later `AnnotationRetarget` in the same
batch repairs it. Single ordinary CLI/TUI edits outside the protocol batch
seam still auto-re-anchor/drop through `History::apply` as before. Nested
undo/redo of a grouped batch validates once after all child substitutions.

`base_revision` is compare-and-swap: a stale value returns `-32001` with
`{expected, actual}`. Protocol v4 changed `action` to the `actions` list; v5
gave `action.preview` its `diff`/`warnings` reply; v6 kept the reply shape and
defined the action catalog's wire form (the explicit-paste-id refusal from v6
was relaxed to validated nonzero ids in this build).

`from` is the optional rational undo anchor; absent means the shared
`Project.playhead`. It is an **input**: the returned `Outcome.playhead` is the
edit's own result, converted from `nle_core::Outcome` frames with
`frames_to_seconds` (a blend midpoint, the moved edge), never an echo of
`from`.

`playhead.set { at }` moves the shared cursor without a model revision change
and emits `playhead`; it returns `{revision, depth, at}`.

The action is the catalog's serde form (`{"action":"split",...}`), not a
parallel DTO. `nile action catalog --json` emits one canonical wire example
per slot from `sample_actions()`; `crates/nle-core/src/action/tests/wire.rs`
pins every slot.

The CLI front door is `nile action preview|apply --file FILE|- [--json]
[--from TIME] [--revision N]`: it parses the same `{base_revision, actions,
from?}` payload, opens the live socket via `Session::open` when a server owns
the project, and otherwise uses the guarded local session. `preview` writes
nothing; `apply` saves one project + history write and checks the stale-file
guard before saving. A live server's `apply` emits one `project_changed` per
accepted call (plus `playhead` when the cursor moved); a multi-action batch is
still one event and one undo entry.

`undo`/`redo` are aliases for `action.apply` with `Action::Undo`/`Redo`.
Both go through one handler function so the revision check and event
emission cannot drift. `from` is ignored for undo/redo: the history restores
its own playhead.

## History

`history.list {sequence?}` returns `{sequence, depth, entries}`: the
undo/redo log of one sequence, newest applied first, then the redo stack in
redo order (`position` restarts at 1 in each half; `state` is `done` or
`undone`, and `depth` is the applied stack's size). It is a **read**: no
revision bump, save, history entry or event. Absent `sequence` means the
active one; an unknown sequence is invalid params (`-32602`), never an empty
list. The log is derived from that sequence's own stack, so a client can
review another timeline without switching the edit scope. Additive, so
`PROTOCOL_VERSION` stays 6.

## Sequences

`sequence.list` returns every sequence summary plus the active id.
`sequence.use` switches the edit scope: it saves `active` and the project file
but does not bump the revision (session state, like the playhead), then emits
`sequence.changed` and, when the stored cursor differs, `playhead`.
`sequence.add` is a model write: it takes `base_revision`, bumps the revision,
persists, and emits `project.changed` then `sequence.changed`. It does not
switch. Both `sequence.add` and `sequence.derive` take an optional `preset`
(missing means balanced for add, the source's tier for derive), and an
optional `canvas` (`16x9`, `9x16`, `1x1`, `4x5`, `4x3`) that resolves to its
width/height and wins over `video` when both are sent, plus an optional `fit`
(`stretch`, `contain`, `cover`). A canvas resolves before a derive spec is
written, so the spec records the size, not the name; an explicit fit is
recorded as `fit`.
`sequence.derive {base_revision, from, name, fps?, video?, canvas?, fit?, preset?}`
is the snapshot copy: it shares the media pool but not the timeline/history,
copies the source timeline and expectations (notes/markers stay on the
source), records any fps/video/fit/preset override in `origin.spec`, does not
switch, and
returns the new `SequenceSummary`. It is the same model-write path as
`sequence.add` (CAS, revision bump, both events). A hand-edited spec with an
unknown or invalid key is a typed refusal, never an ignored override.
Additive, so `PROTOCOL_VERSION` stays 6.
`sequence.regenerate {base_revision, id, force?, preset?, inherit?}` refreshes
a `Derived` sequence from its current source: the same CAS/save/events path as
derive, without switching. It reapplies the spec's fps/video/fit/preset and any
audio-source pin; the target's playhead clamps to the new timeline (emitting
`playhead` when the target is active and moved). An absent `preset` keeps the
recorded derive choice, `preset` re-pins that tier in the regenerated spec, and
`inherit: true` clears the pin and follows the source. `preset` and `inherit`
conflict. `manual_edits > 0` refuses unless `force` is set; force discards the
target's edits and resets its undo stack. Annotations become fresh copies of
the source expectations. Additive, so `PROTOCOL_VERSION` stays 6.
`sequence.preset {base_revision, id, preset?, inherit?}` sets that sequence's
default export tier by id (it need not be active): send a `preset` to set it
(and pin it on a derived sequence), or `inherit: true` to drop the pin and
follow the source. An absent `preset` without `inherit: true` is refused, as
is sending both; CAS, revision bump, save, then `project.changed` +
`sequence.changed`. Every `SequenceSummary` carries `preset`. `sequence.fit {base_revision, id, fit}` sets the fit by id on the
same CAS/save/events path; `fit` is `stretch`, `contain` or `cover`. Every
summary carries `fit`, missing reads as `stretch`. Additive, so
`PROTOCOL_VERSION` stays 6.
`sequence.audio {base_revision, audio}` sets the active sequence's
loudness/fade settings. `audio` is the model's `AudioSettings` serde form
(`{"normalize":bool,"fade_in":"1/2","fade_out":"1/1"}`; missing fields default
to off/zero). It is a model write recorded on the active sequence's undo
stack: CAS, revision bump, save, then `project.changed` + `sequence.changed`.
Every `SequenceSummary` carries the current `audio`, so `sequence.list` and
the reply show the setting without a `project.show`. Additive, so
`PROTOCOL_VERSION` stays 6.
`sequence.audio_source {base_revision, id, source}` sets where that sequence's
sound comes from by id (it need not be active). `source` is `mix` (embedded
video sound plus audio tracks, the default) or `tracks` (audio tracks only).
It is a model write like `sequence.fit`: CAS, revision bump, save, then
`project.changed` + `sequence.changed`. Every `SequenceSummary` carries the
current `audio_source`. Additive, so `PROTOCOL_VERSION` stays 6.

Every `SequenceSummary` carries the current `fit`, so `sequence.list` and the
reply show the framing without a `project.show`. It also carries
`audio_source` (`mix` or `tracks`), so a client can see whether a video
clip's embedded sound joins the mix.
Every `SequenceSummary` also carries `origin` and `manual_edits`, so a remote
client can show provenance and the regeneration gate exactly as the local
CLI/TUI do (`from #N`, `N manual edit(s)`). `origin` is a summary enum, not the
model's `SequenceOrigin`: `{"kind":"root"}` or `{"kind":"derived","from":N}`.
An unknown `kind` decodes as `unknown` instead of failing the reply, so a
newer peer's origin stays readable (and serializes back as
`{"kind":"unknown"}`). The derive `spec` is model state and stays out of the
summary — a client that needs it reads `project.show`. A missing
`origin`/`manual_edits` reads as root and 0, so an older peer's summary
parses. Additive, so `PROTOCOL_VERSION` stays 6.

Actions apply to the active sequence. A client that wants another timeline
calls `sequence.use` first; there is deliberately no per-call sequence field,
so one request has one unambiguous scope. Undo is the active sequence's stack.

## Media

`media.list` returns the shared pool summarized per asset: path, duration,
picture size/fps, audio, and scoped usage pairs `{sequence, segment}` across
every sequence. A segment id is a clip or a transition, and is only unique
within its sequence.
`media.add` takes `{base_revision, paths}` and probes every file before
mutating, so one bad path leaves the pool untouched. New files are one undo
entry (`action.apply`/`undo` sees it); already-pooled paths are returned
without a change and do not bump the revision. Removal is the catalog action
`AssetRm`, not a separate `media.*` method. Directories are not expanded here;
the CLI/picker owns that.

The `used_by` shape changed in protocol v3: it is a list of `{sequence,
segment}` pairs, because clip ids repeat across sequences.

## Annotations

`annotation.list {sequence?}` returns `{sequence, annotations}` for that
sequence (default: the active one); an unknown sequence is invalid params.
Mutations are the catalog actions `annotation_add`, `annotation_add_at`,
`annotation_add_sequence`, `annotation_retitle`, `annotation_remove` and
`annotation_resolve`; each is one undo entry on the active sequence's stack.
A source anchor is a media time (`asset` or group clock), so timeline edits do
not move it; a timeline anchor is `{clip, source}` and follows the clip; a
sequence anchor is an absolute `{time}` point and stays put (a gap-capable
traditional marker). This method is additive, so
`PROTOCOL_VERSION` stays 6.

`annotation.check {report, sequence?, id?}` evaluates a render report against
the expectations on its sequence and returns `{report, checks, summary}`. The
report is the **render artifact** (`out.mp4.report.json`, or the video path
that maps to it), so a verdict cannot outlive the render it describes. It is a
**read**: no save, revision bump, history entry or event. An explicit
`sequence` must agree with the report's; a missing/corrupt report or a
sequence the project does not have is invalid params (`-32602`), never an
empty pass, while an unknown `id` filters the set to nothing. `report` must be
an absolute path (after `~` expansion): the server's cwd is its own, so a
relative path would name a different file than the client meant. Additive, so
`PROTOCOL_VERSION` stays 6.

## Analysis

`analysis.add {asset, words}` stores a transcript in the project's analysis
state (`.nile/<project-id>/analysis/transcripts/t1-…`) and returns `{hash}`. Words
are source seconds; the server checks the asset and its probed duration. It
writes analysis state only: no project save, revision bump, history entry or
event. Malformed words are `-32602`; a read-only, corrupt or otherwise failing
store is `-32603` (internal). Additive, so `PROTOCOL_VERSION` stays 6.

`analysis.detect {asset, start?, duration?, fps?, width?, height?, labels,
min_confidence?, analyzer?}` and `analysis.audio {asset, start?, duration?,
window?, sample_rate?, channels?, analyzer?}` sample one pooled asset window
(windows are exact rational seconds, like every other time) and return the
stored `a1-…` `{hash}`. They share the CLI's reusable run path, so a wire
request and `nile analysis detect`/`analyze-audio` store the same product for
the same window. Analysis is beside the project, not in it: no save, revision
bump, history entry or event. A missing asset/stream or a bad window is
`-32602`; sampling and product-store failures are `-32603`. Additive, so
`PROTOCOL_VERSION` stays 6.

`analysis.run {asset, input, start?, duration?, fps?, width?, height?,
sample_rate?, channels?, window?, task, params?, analyzer}` runs an
allowlisted analyzer's **own** task and stores the `external` product it
writes; nile never interprets the payload. `input` is `frames` or `audio` and
selects which sampler fields are legal (a frame-only field on an audio run, or
the reverse, is `-32602`). `analyzer` is required and must be a
startup-allowlisted external key — `bundled` is refused, because the compiled
child has no expert tasks — and the child must advertise `task` in its
handshake; an unknown key, a path-like value or an unadvertised task is
`-32602`. `params` is opaque JSON (absent means `{}`). For an audio input,
`window` is forwarded to the child as the host-normalized per-channel
`window_samples`; absent sends none. The product summary carries `schema`
(`clip.frame_stats/1`) and no frame/window count. Additive, so
`PROTOCOL_VERSION` stays 6.

`analysis.list {kind?}` returns `{items}` with one summary per stored record,
ordered by address within family: transcripts carry `hash`, `asset`, `words`;
products carry `hash`, `analyzer`, `version`, `sample_version`, `result`
(`mean_luma`/`subject_boxes`/`audio_levels`/`external`), `schema` for an
external result, and `frames` or `windows`. `kind` is `transcript` or
`product`; absent lists both, an unknown spelling is `-32602`. `analysis.get
{hash}` returns `{kind, transcript}` or `{kind, product}` after re-validating
the stored bytes. A malformed prefix/address or an absent address is `-32602`;
a corrupt file is `-32603`. A record whose JSON exceeds 48 MiB is also
`-32603`: one record must fit a single wire line (the client abandons a
line over 64 MiB). An external payload is capped at 16 MiB by the product
schema, so it always fits. Pagination/streaming is the follow-up; an
over-large `analysis.add` can be stored but not read back until then. All of
these are **reads**: no save, revision bump, history entry or event.

**The allowlist gates external analyzers.** A request's `analyzer` names a key
in the server's startup `NILE_ANALYZER_ALLOW` JSON map (`{"face":
"/abs/path/detector"}`); absent or `bundled` runs the child compiled into
`nile`. The server never resolves a path from a request: a path-like value, an
empty/unknown key or a malformed map at startup is refused. The local CLI keeps
`--analyzer /abs/path` and `NILE_ANALYZER`, and now accepts it for audio too.

**The detector runs outside the handler lock.** `ServeHandler` is shared by
every socket connection behind one mutex. `ConnectionHandler::handle` resolves
only the asset/probe/allowlist/request into an owned job under the lock, drops
it, and then samples and runs the child; a slow detector cannot stall a second
connection's `project.show`. A poisoned handler still serves analysis reads
and runs (they touch `analysis/`, never the project model); it stays read-only
for project writes.

`transcribe {asset, audio?, audio_group?, ranges?, model?, glossary?,
language?, diarize?, diarization_out?, force?}` runs the same ASR/diarization
body as `nile transcribe` and returns `{transcript, turns?}`. Exactly one of
`audio`/`audio_group` is required; `ranges` are exact rational
`{start,end}` windows, validated and merged before the sidecar (a reversed or
empty span is invalid params naming that span, never a silent whole-file
fallback); relative `audio`/`diarization_out` paths are invalid params because
the server's cwd is its own. It writes analysis state only
(cache, transcripts, turns), so no project save, revision bump, history entry
or event. The command resolves the project-side inputs under the handler lock
and runs ffmpeg/Python outside it, like the analysis jobs. Additive, so
`PROTOCOL_VERSION` stays 6.

## Intents

`intent.list {sequence?}` and `intent.get {id}` read the store beside the
project; `intent.list` filters on the recorded target sequence and both are
plain reads (no revision bump, save, history entry or event). Each list row
carries the primary counts plus an optional `alternate` `{sequence,
sequence_plan, actions, expectations}` block (omitted when there is none;
additive, so the protocol version stays 6), so a panel can show both aspects
without a get.
`intent.propose {expert, expert_version, sequence, title, brief?, scope?,
sequence_plan?, payload?, actions?, expectations?, alternate?, artifacts?,
base_revision}`
stores a `Proposed` intent. The server constructs
`Actor::Agent("<expert>/<version>")` from the request — never from a client
string. Propose, approve, skip and reject never move the project revision.

`intent.approve {id, by}`, `intent.skip {id, by, policy?, reason?}` and
`intent.reject {id, by, reason?}` are optional legacy store transitions
carrying a **trust-based** `by` claim (a single-user workflow, not
authentication): `Agent` is refused for all three, a human may approve/reject
(and skip when the policy's `skip_by` allows it), and a `Policy(id)` skip needs
a configured policy whose `expert` matches. The refusal is invalid params
(`-32602`), like any rejected request. Normal expert runs do not need them:
a `Proposed` intent applies directly (`--propose-only` is the client choice to
stop before apply).

`intent.preview {id}` simulates the sequence plan, action batch and
expectations on a clone and returns the same `preview` shape as
`action.preview` (outcome + `diff` + `warnings`); it writes nothing. A plan
whose action batch cannot simulate refuses with its typed error.

`intent.apply {id, base_revision}` is the only project write. Its reply also
carries `sequences` (every sequence the apply created, in apply order) so a
dual-aspect client can render both. A primary without a plan is not in the
list; it names its existing sequence in `sequence`. Both the request
token and the intent's own `base_revision` must equal the live revision; either
mismatch is `-32001` with `{expected, actual}` (the intent-baseline case also
carries `intent`, so a batch driver knows which entry to re-propose). A
`Proposed` or legacy-approved intent may apply, then the sequence plan
(`create`/`derive`) runs first, its new sequence becomes the target, and the
actions plus expectations form
one undo entry on that sequence's stack. An optional `alternate` work item
(its own plan/actions/expectations/payload) runs after the primary, so a
dual-aspect intent creates both sequences under one CAS check; the primary is
selected again afterwards. Sequence creation itself is not undoable anywhere
in nile, so one undo reverses the active sequence's actions and expectations
while leaving both created sequences. Apply bumps the revision, saves project
and history, emits `project.changed` (and `sequence.changed` when a plan ran,
plus `playhead` when the cursor moved), and only then marks the intent
`applied` in the store. If that final store write fails, the project is
already saved: the reply still reports the successful update with its events
and a warning, the stored intent keeps its pre-apply state for a person to
inspect, and the project revision moved so a retry conflicts instead of
duplicating the edit.

Additive, so `PROTOCOL_VERSION` stays 6. MCP deliberately exposes no
approve/skip/reject/apply intent tool.

## Jobs

Jobs are **server-owned** and durable: `nile serve` is the only writer. A
submit takes `{base_revision, output, sequence, export}` and first writes a
project snapshot (`.nile/<project-id>/jobs/<id>/project.json`) and then the record
(`job.json`), both atomically. The record keeps the snapshot's `revision` and
the chosen `sequence`; the renderer reads only that snapshot, so an edit after
submit cannot change the deliverable or its report. `output` must be absolute
(the server's cwd is its own); a relative path is invalid params, like
`annotation.check`.

The record is the wire DTO (`nle_core::jobs::JobRecord`):

```text
{version, id, state, revision, sequence, output, export,
 created_at, started_at?, finished_at?, progress: {done, total},
 report?, error?, snapshot}
```

`state` is `queued | running | done | failed | cancelled | interrupted`;
`export` is `{preset: "preview"|"balanced"|"max", crf?, encoder_preset?}` —
deliberately narrow. Engine, bitrate, chunk workers and the chunk cache are
deferred: a job renders one cancellable graph, so a parallel knob would be a
promise the queue cannot keep.

One export runs at a time in submission (id) order. `queued` survives a
restart; a `running` job is marked `interrupted` at startup and never silently
resumed. `job.cancel` drops a queued job, or sets the flag the running
export's ffmpeg poll loop checks (the child is killed and the hidden temp
output removed). It returns the record as of the call: a running job may still
read `running` until its child is reaped and the terminal event fires. An
unknown id or a terminal job is invalid params (`-32602`), never a silent
no-op. The render writes to a hidden temp beside `output` and publishes it
without replacing an existing file. The primary publish is an atomic hard link
(the temp and output share one inode until the temp is removed). Where a link
is impossible, it copies into a second hidden `.copy` temp in bounded chunks
(checking cancellation between them), syncs it, checks the final name one last
time and renames the complete copy into place. A crash or cancel therefore
leaves only a sweepable hidden file, never a truncated deliverable; a file that
appears after submit is left untouched and the job fails. A concurrent creator
that lands between the final check and the rename is the documented residual
(std does not expose a no-replace rename). A cancel racing that final rename
can still lose: the rename is the commit point, so the job may land `done`.

`job.submit` is compare-and-swap: a stale `base_revision` is `-32001`. It is
not a model write — the project revision, history and playhead do not move —
but its snapshot is project data, so the read-only latch gates it like a
model write: after a save failure or a handler panic the submit is refused
rather than rendering a half-applied state. A submit is invalid params
(`-32602`, naming it) when the output already exists on disk (a finished job's
deliverable or any unrelated file/directory) or while a **non-terminal** job
already owns the same output path. The live-owner scan runs first, so a submit
racing a published-but-not-yet-terminal job names that job instead of the file.
Identity is the canonical whole path when the file exists (so a symlinked final
file aliases its target), else the canonical parent plus the file name, so `..`,
a symlinked parent and a symlinked final file do not bypass either guard. The
queue checks existence, scans for a live owner and creates the record under its
lock, so two clients cannot both claim one deliverable even when both passed
their own preflight check. The client batch plan uses `symlink_metadata`, not
`exists()`, so a dangling symlink or directory refuses before any submit.
`job.list`
returns `{revision: <live>, jobs}` (the revision is context, not a CAS token);
`job.get`/`job.cancel` return the same record shape as submit.
`job.remove {id}` deletes a **terminal** job's `job.json` and snapshot and
returns the removed record; a queued or running job is invalid params (cancel
it first), as is an unknown id.

`job.prune {keep, older_than_days?}` is retention across jobs and returns
`{removed: [id…], failed?: [{id, error}…]}` (removed oldest first). Only
terminal jobs are candidates: the newest `keep` are always retained, and
`older_than_days` further requires the job's finish time (its creation time
if it never started) to be older than `now - days`; ties break on id, which is
submission order. Queued and running jobs are never pruned, so the server and
not the client owns the plan. A directory that cannot be deleted does not
abort the pass: it is reported in `failed` while the rest are removed.
Additive, so `PROTOCOL_VERSION` stays 6.

`nile job batch` adds no method: it is a client-side loop over `job.submit`.
It reads `hello` and `sequence.list` once, refuses duplicate or unknown ids and
an existing `sequence-<id>.mp4` before submitting, then submits every target
with that one `base_revision`. A concurrent model write makes the remaining
submits fail (the batch names the jobs already queued); it does not switch
revisions midway. The per-submit output guard above (existing file or a live
owner) is what refuses a second batch's path; a batch that queues nothing after
a submit failure removes
exactly the directory components it created (innermost first, only while
empty).

Job ids are never recycled: `.nile/<project-id>/jobs/.next-id` keeps the high-water
mark, because a pruned or removed highest id would otherwise let the next
submit reuse it. Removal advances the marker before the directory disappears,
which also covers a project written before the file existed; an unreadable or
non-positive marker is an error, not a directory-scan rebuild. A server start
also sweeps crash leftovers: a hidden `.name.jobN.ext` render temp and its
`.name.jobN.ext.copy` publish stage are deleted only when they are exactly the
`nle_core::jobs::partial_path`/`copy_path` of a **terminal** record (the
executor publishes or removes them before the terminal write); a
queued/running temp, another record's output, or an unexplained file is left
for a human. The executor and
the sweep share those functions, so their naming cannot drift.

`JobRecord` ignores unknown fields so a record from a newer build still parses
far enough to hit the `version` check; startup logs and skips a corrupt or
newer record and keeps its directory. `JobQueue::start` selects the job's
`sequence` on the snapshot before computing the frame total, and finish reuses
that total for the progress record.

## Time
`from`, `Outcome.playhead`, `SetSpeed.rate`, and event `at` are rational
strings (`"1/2"`, `"30000/1001"`). Action targets (`at`, `to`) stay the
catalog's f64 fields and snap to the frame grid; outcomes and events are
exact.

## Action vocabulary

The nested values reuse the model's serde forms, not a separate wire spelling:

- `kind`: `"Dissolve"` | `"FadeBlack"` | `{"Dip":{"color":{"r":…,"g":…,"b":…}}}`; `TrackKind`: `"Video"` | `"Audio"`.
- `effect`: `{"Crop":…}`, `{"Scale":…}`, `{"Offset":…}`, `{"Eq":…}`,
  `{"Lut":…}`.
- `segment`: `{"Clip":…}`, `{"Gap":…}`, `{"Transition":…}`.
- `annotation_add`: `kind` is `{"kind":"note","text":…}` or
  `{"kind":"marker"}`, and `anchor` is `{"on":"source",
  "source":{"of":"asset","id":1},"time":"1/2"}` (or `"of":"group"`) — the
  persisted `Annotation` forms, not a parallel spelling.
- `annotation_add_sequence`: `{at, kind}`; the core grids `at` and stores
  `{"on":"sequence","time":…}`. A point marker uses this.
- `annotation_add_at`: `{track, at, to?, kind}`; `to` is omitted for a point.
  The core resolves the clips under `at`/`to` to
  `{"on":"timeline","start":{"clip":1,"source":"1/2"},"end":…}`, so a client
  needs no project access to build the anchor. A point is a frame reference
  (half-open); a range end resolves closed at a clip's tail, and a range start
  at a cut belongs to the following clip.
- `annotation_retitle`: `{id, text}`; a blank marker text clears its title.
- `target`: `{"at":…}`, `{"clip":…}`, `{"segment":…}`.
- `edge`: `"in"` | `"out"`; `GapLen`: `{"frames":…}` or `{"seconds":…}`;
  `TransitionLen`: `{"frames":…}`, `{"seconds":…}` or `{"percent":…}`.

That is the no-parallel-DTO tradeoff. Normalizing it would change persisted
`nile.json`/history types and needs a project/history version bump.

## Events

`project.changed`, `playhead` and `sequence.changed` are notifications: no
id, no response. `sequence.changed` carries the active id and the current
revision (unchanged by a pure switch, bumped by
`sequence.add`/`derive`). The server
writes a successful response before its request-path events; the client buffers
events seen before a response and `next_event()` reads those after it.
Unknown or malformed notifications are skipped and counted
(`Client::skipped()`); a malformed **response** is fatal. Request-triggered
events still ride the connection's reply; worker events are pushed live.

`job.progress {id, state, progress}` fires while a render advances (throttled
per render tick; while no client is connected the bus coalesces per id, so a
pending update is replaced rather than appended). Progress is advisory and
recovered by `job.get`. `job.changed {id, state,
report?}` marks every terminal transition; startup emits it only for the
records **this** run flipped `running` → `interrupted`, never for historical
ones. `report` is the retained sidecar for a `done` job.

Worker and startup events go through one `EventBus`
(`crates/nle-cli/src/serve/events.rs`) to
every live connection's writer thread as they happen; a client connected while
the queue is idle sees `job.progress`/`job.changed` without issuing another
call. Requests and events share one FIFO `Outgoing` channel per connection
(`ChannelWriter` implements `Write`), so a frame is never split: the reply's
payload and newline are one channel item and a live event can only land before
or after the complete line (a worker event may precede an unrelated reply;
notifications have no reply ordering to preserve). With **no** connection
registered the bus buffers, coalescing progress per id and keeping terminal
events; the next `connect` flushes that backlog up to the connection's queue
bound before new emissions (the tail of a pathological backlog is dropped). A
failed write drops only that connection (its sender is pruned), so one dead
client cannot suppress events for the rest. Each writer channel is bounded: a
reader that stops draining it drops events (progress and, if it stays stalled
past the bound, terminal ones too) rather than growing the bus without bound.
The durable record is authoritative: progress is advisory and `job.get`
recovers both position and terminal state, so a watcher that suspects a
dropped event re-reads the job. A terminal
transition triggered by a call — a queued `job.cancel` — is broadcast, so a
watcher on another connection exits instead of blocking forever.
`remove`/`prune` are request-path calls: their replies carry the removed job or
the prune report, and the bus drops that job's buffered events; another client
sees the durable state via `job.list`/`job.get`. One writer thread per connection keeps stdout
protocol-only; the reader thread keeps the partial-frame deadline and
`serve.lock` semantics.

## Transport

- Requests need an id. Notifications (no id or null) are ignored, not
  answered. JSON-RPC batches are not supported.
- `MAX_LINE` is 64 MiB of payload (excluding the newline); an over-cap line
  ends the connection with `LineTooLong`.
- Timeouts belong to the transport owner, not this crate: the socket uses
  `set_read_timeout`, `--stdio` polls a pump thread. The **server** adapters
  keep an idle connection open indefinitely, and give a frame 5 s from its
  first byte to reach a newline — bytes that keep flowing do not extend it
  (`FrameDeadline` in `crates/nle-cli/src/serve/transport.rs`). On expiry a
  socket connection closes; `--stdio` has one connection, so it ends the
  process cleanly (exit 0). `--stdio` replies also use a non-blocking writer
  queue: a peer that stops draining stdout gets a `WouldBlock` clean exit
  instead of wedging the serve loop and its writer join
  (`stdio_backpressure_does_not_wedge_the_loop`). The **CLI client** sets its own read deadline:
  30 s per request (`CLIENT_READ_TIMEOUT`) and 120 s of silence in
  `job watch` (`JOB_WATCH_IDLE_TIMEOUT`), before `BufReader` wraps the socket
  (`crates/nle-cli/src/session/remote.rs`, `crates/nle-cli/src/cmd/job.rs`).
  A timeout is fatal, because the stream may be mid-frame.
- `deny_unknown_fields` covers call params and nested action fields; a typo is
  invalid-params, not a silent default.
- A null-id error is surfaced as `ClientError::Server`, preserving its code.
- Invalid UTF-8 gets a null-id parse-error response and the loop continues;
  only an over-cap line ends the connection. A peer can only deny itself.

## Serve

`nile serve` binds `.nile/<project-id>/session.sock` and takes its lock, then
loads the project, its history sidecar, and the yank register (or uses one
stdin/stdout connection with `--stdio`). It is a **single-writer** interface:
a `serve.lock` beside the socket serializes startup, one server owns the
socket, a second server refuses, and multiple client connections are
serialized through one handler except
`analysis.detect`/`analysis.audio`/`analysis.run`: those resolve their asset
and request under the handler and run the sampler/detector outside the lock
(see the analysis section below).
A standalone local TUI (`nile edit` with no live socket) takes the same lock
through `session/lock.rs`; a TUI attached to a server does not take a second.
Socket mode binds and takes the lock **before** the handler is built, so a
refused second server cannot recover the job queue or spawn a dispatcher.
`--stdio` takes the same lock before loading; `--no-lock` is the explicit
opt-out for pipes and test harnesses that own the project directory, so a
second pipe server cannot appear by accident.
A killed server leaves its socket and lock behind; a killed standalone TUI
leaves only the lock (plus any sidecars, such as `history.json`, it had
already written). The next start checks the lock PID and clears a dead
owner's state; the lock's second line names the owner (`serve`, `tui` or
`mcp`). One-shot CLI edits remain file-based. Before every call the server
tries to adopt a foreign write by comparing the project and history stamps it
last read or wrote; a mutation requires the reload, so the caller's stale
`base_revision` fails CAS instead of overwriting the CLI's edit. A read keeps
its snapshot if the new files cannot be read (a missing project is not a
foreign snapshot); a mutation returns an internal error instead of saving
over it. `nile edit` attaches to the socket when it is live. The
socket path is `sun_path`-limited (about 108 bytes on Linux), so very deep
project trees fail in the pre-bind liveness `UnixStream::connect` (context
"check the project socket"), before `UnixListener::bind`. Action mutations go through one `apply`, which
owns CAS, the edit, playhead conversion, saving, and events.
`sequence.use`/`sequence.add`, `media.add` and `job.submit` are separate
paths, but they use the same writeability, revision and save/poison helpers.
A failed save, or a handler that panicked while it held the shared lock,
poisons every later project mutation (and `job.submit`); reads reflect the
in-memory model. On a poisoned mutex `ConnectionHandler::handle` recovers the
value, latches the handler read-only **before** `clear_poison`, and drops the
panicked call's queued events before dispatching the new call: the mutex is
usable again, but `ensure_writable` still refuses the write.

The server shares the TUI's media-frame playhead anchor on the base video
track: a media edit keeps the same source frame, falls back to the seam when
the clip disappears, and clamps into the new timeline. `Outcome.playhead` and
`playhead` events report the resulting cursor when it moves; undo/redo use
their restored position, and track/pool changes leave it clamped. Recorded
history uses `Actor::Agent("nile-serve")`.

A save failure poisons mutations: the failing call gets `internal`
(`save failed: …`) and every later mutation is refused with
`internal error: server is read-only after a failure: {reason}`; reads
continue. A handler panic gets no reply at all — the connection drops with the
panic — but it latches the same refusal for the next connection.
`timeline.edl` returns the `edl://` URL that `nile edl` prints, and its
`track` is 0-based while the CLI flag is 1-based. `stdout` is protocol-only:
no `say!`/`println!`; logs go to stderr or `NLE_LOG`.

## MCP

`nile mcp` is a thin Model Context Protocol adapter on stdio. It builds the
same in-process `ServeHandler` as `nile serve --stdio` (so the action
preview/apply seam, saving, CAS and events are shared, not reimplemented),
opens the job store read-only, names history edits `Actor::Agent("nile-mcp")`,
and takes
`serve.lock` with owner `mcp` before loading anything. `--stdio` serving takes
the same lock before loading; `--stdio --no-lock` is the explicit pipe/test
opt-out. The MCP process is the one that owns the lock while it runs.

The transport is JSON-RPC 2.0 over NDJSON with the MCP lifecycle:
`initialize` (echoes one of `2024-11-05`, `2025-03-26`, `2025-06-18`, else
falls back to `2024-11-05`), `notifications/initialized` (ignored),
`ping`, `tools/list`, `tools/call`. Unknown methods are `-32601`, malformed
JSON `-32700` (null id) and invalid params `-32602`; a tool execution failure
(including a stale CAS) is a successful `tools/call` reply with
`isError: true`, so an agent can read it and recover.

Tools map one-to-one onto wire calls: `project_show` (`project.show`),
`sequence_list`, `sequence_use {id}`, `action_preview {actions}`,
`action_apply {actions, from?, base_revision?}`, `annotation_list {sequence?}`,
`history_list {sequence?}`, `job_list`, `job_get {id}`. The adapter tracks the model revision from
`hello`, replies and `project.changed` and advances it on every reply before
using it as `base_revision`. `base_revision` on `action_apply` is an optional
override for a client that already holds a snapshot; a conflict (including an
explicitly stale value) returns `-32001` in the `isError` body with
`{expected, actual}`. The tracked token itself is already current, so recovery
is re-reading the model with `project_show` before rebuilding the edit, not
refreshing the token.

Jobs are read-only in MCP: `job_list`/`job_get` open the durable store without
recovery or a dispatcher, so starting an agent session cannot execute a queued
render or flip a crashed `running` record. Submit/cancel/remove/prune and live
job events are deferred.

## Tests

`crates/nle-cli/tests/serve_intent.rs` pins the intent lifecycle over stdio:
propose/preview/approve/skip/reject/apply, agent refusals, both CAS tokens,
the one-undo batch, the expectation annotation and the CLI's apply path.

`crates/nle-cli/tests/mcp.rs` scripts `nile mcp` on a synthetic two-sequence
project: initialize, tools/list, every tool, a sequence switch whose following
edit lands on the new active sequence, persistence, a queued job that stays
queued (no dispatcher), the lock, unknown tool/method, malformed JSON and an
explicit stale-CAS override. Unit tests cover the notification envelope, the
capped line reader (invalid UTF-8 and over-`MAX_LINE`).

`crates/nle-protocol/tests/wire_{call,catalog,rpc,event,transport,intent}.rs`
share `tests/common/mod.rs`: `wire_call` pins golden requests, omitted
params, and the summarized sequence origin/manual-edit fields,
`wire_catalog` walks every action slot, `wire_rpc` the handler round trips
and revision conflicts, `wire_event` notification ordering and replay,
`wire_transport` envelopes, ids, parse errors and notifications, and
`wire_intent` the intent call/apply round trip plus the summary list and its
alternate counts. The line
cap is unit-tested in `transport.rs`
(`the_line_cap_accepts_the_limit_and_rejects_one_more`).
`crates/nle-core/src/action/tests/wire.rs` covers every action slot.
