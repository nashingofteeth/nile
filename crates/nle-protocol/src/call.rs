//! The typed call catalog and its results.
//!
//! A [`Call`] is the `method` + `params` half of a request; the transport
//! adds `jsonrpc` and `id`. The enum, its wire names, and [`METHODS`] are
//! generated from one list by the internal `wire_catalog!` macro, so a new
//! method cannot leave a stale name table behind.
//!
//! Decoding is explicit so an unknown method is a *method-not-found* error
//! and a known method with a bad field is *invalid-params* — the two
//! failures a client needs to tell apart.

use std::path::PathBuf;

use nle_core::analysis::{
    AnalysisProduct, AnalyzerInfo, ProductKind, ProductSummary, Transcript, TranscriptSummary, Word,
};
use nle_core::jobs::{ExportPreset, JobExport, JobRecord};
use nle_core::{
    Action, Actor, Annotation, ArtifactRef, AudioSettings, CanvasPreset, CheckReport, Fit,
    HistoryEntry, Intent, IntentExpectation, IntentScope, IntentSequence, Project, ProjectDiff,
    Seconds, Sequence, VideoSettings,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::intent_summary::IntentListReply;
use crate::rpc::RpcError;

/// The wire schema version, independent of the `nile.json` project version
/// and the crate version. Bump it for a breaking method, field, or unit
/// change. Additive methods and events stay on the current version;
/// `hello.methods` is the fine-grained capability list.
pub const PROTOCOL_VERSION: u32 = 5;

wire_catalog! {
    /// A typed request. `base_revision` is the compare-and-swap token: the
    /// handler refuses a mutation if the live document has moved on.
    pub enum Call, methods: METHODS {
        /// The whole project document (the same JSON `nile show --json` prints).
        ProjectShow = "project.show";
        /// Protocol and project metadata, plus the served method names.
        Hello = "hello";
        /// The composite monitor EDL, or one track's (0-based) when `track` is set.
        TimelineEdl {
            /// A 0-based track index; absent means the composite.
            #[serde(default)]
            track: Option<usize>,
        } = "timeline.edl";
        /// Run actions against a copy and report what would change. They
        /// form one undo step but preview writes nothing.
        ActionPreview {
            /// The revision the caller built its actions on (the CAS token).
            base_revision: u64,
            /// The catalog actions to preview as one undo step.
            actions: Vec<Action>,
            /// The undo anchor for the hypothetical edit; absent means the
            /// document's shared playhead.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            from: Option<Seconds>,
        } = "action.preview";
        /// Run catalog actions as one undo step. A single-element list keeps
        /// the normal action path and `Action::Undo`/`Redo` aliases; a
        /// multi-action batch rejects undo/redo.
        ActionApply {
            /// The revision the caller built its actions on (the CAS token).
            base_revision: u64,
            /// The catalog actions to run as one undo step.
            actions: Vec<Action>,
            /// The undo anchor; absent means the document's shared playhead.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            from: Option<Seconds>,
        } = "action.apply";
        /// Undo the active sequence's last recorded change.
        Undo {
            /// The revision the caller undoes from (the CAS token).
            base_revision: u64,
        } = "undo";
        /// Redo the active sequence's last undone change.
        Redo {
            /// The revision the caller redoes from (the CAS token).
            base_revision: u64,
        } = "redo";
        /// The undo/redo log for a sequence; a read that changes nothing.
        HistoryList {
            /// The sequence to inspect; absent means the active one.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u32>,
        } = "history.list";
        /// Every sequence in the project, with the active id.
        SequenceList = "sequence.list";
        /// Switch the active sequence (session state, like the playhead).
        SequenceUse {
            /// The sequence to make active.
            id: u32,
        } = "sequence.use";
        /// Add an empty sequence; a model write guarded by CAS.
        SequenceAdd {
            /// The revision the caller builds the new sequence on (the CAS token).
            base_revision: u64,
            /// The new sequence's display name.
            name: String,
            /// Frame rate; absent leaves the new sequence's rate unset until a
            /// clip (or `sequence add --fps`) supplies one.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            fps: Option<Seconds>,
            /// Picture settings; absent leaves the canvas unset until a clip
            /// (or `sequence add --width/--height`) supplies one, and export
            /// refuses with "no output size set" until then.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            video: Option<VideoSettings>,
            /// Named output canvas; when set it wins over `video`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            canvas: Option<CanvasPreset>,
            /// Fit mode; absent means stretch.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            fit: Option<Fit>,
            /// Default export tier; absent means balanced.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            preset: Option<ExportPreset>,
        } = "sequence.add";
        /// Copy a sequence snapshot into a new sequence (not active). The
        /// source and copy share the media pool but not timelines/histories.
        SequenceDerive {
            /// The revision the caller builds the copy on (the CAS token).
            base_revision: u64,
            /// The sequence id to copy.
            from: u32,
            /// The new sequence's display name.
            name: String,
            /// Frame rate; absent inherits the source's rate.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            fps: Option<Seconds>,
            /// Picture settings; absent inherits the source's.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            video: Option<VideoSettings>,
            /// Named output canvas; when set it wins over `video`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            canvas: Option<CanvasPreset>,
            /// Fit mode; absent inherits the source's.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            fit: Option<Fit>,
            /// Default export tier; absent inherits the source's.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            preset: Option<ExportPreset>,
        } = "sequence.derive";
        /// Regenerate a derived sequence from its current source; a model
        /// write guarded by CAS. The target keeps its id/name/active flag and
        /// playhead (clamped); annotations become the source's expectations.
        SequenceRegenerate {
            /// The revision the caller regenerates on (the CAS token).
            base_revision: u64,
            /// The derived sequence to refresh.
            id: u32,
            /// Discard the target's manual edits and reset its undo stack.
            #[serde(default)]
            force: bool,
        } = "sequence.regenerate";
        /// Set the active sequence's audio-post settings; a model write
        /// guarded by CAS.
        SequenceAudio {
            /// The revision the caller builds the change on (the CAS token).
            base_revision: u64,
            /// Loudness and fade settings for the active sequence's mix.
            audio: AudioSettings,
        } = "sequence.audio";
        /// Set one sequence's default export tier; a model write guarded by
        /// CAS. Unlike `sequence.audio`, `id` need not be the active sequence.
        SequencePreset {
            /// The revision the caller builds the change on (the CAS token).
            base_revision: u64,
            /// The sequence whose default tier changes.
            id: u32,
            /// The new default quality tier.
            preset: ExportPreset,
        } = "sequence.preset";
        /// Set a sequence's fit mode; a model write guarded by CAS.
        SequenceFit {
            /// The revision the caller builds the change on (the CAS token).
            base_revision: u64,
            /// The sequence whose fit changes.
            id: u32,
            /// The new fit mode.
            fit: Fit,
        } = "sequence.fit";
        /// The media pool, summarized for a client.
        MediaList = "media.list";
        /// Probe and add files to the shared media pool as one undo step.
        MediaAdd {
            /// The revision the caller builds the add on (the CAS token).
            base_revision: u64,
            /// Files to probe and add to the shared pool.
            paths: Vec<PathBuf>,
        } = "media.add";
        /// Move the shared playhead (session state, like sequence.use).
        PlayheadSet {
            /// The new playhead position, in exact rational seconds.
            #[serde(with = "nle_core::time::rational_ser")]
            at: Seconds,
        } = "playhead.set";
        /// Notes and markers for one sequence (default: the active one).
        AnnotationList {
            /// The sequence to list; absent means the active one.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u32>,
        } = "annotation.list";
        /// Check a render report against the expectations on its sequence.
        /// A read: it evaluates the sidecar and changes nothing.
        AnnotationCheck {
            /// The exported video or its `.report.json` sidecar.
            report: PathBuf,
            /// Restrict the check to this sequence; absent means the active one.
            #[serde(default)]
            sequence: Option<u32>,
            /// Annotation ids to check; empty means every expectation.
            #[serde(default)]
            id: Vec<u32>,
        } = "annotation.check";
        /// Store a transcript for an asset in the project's analysis state.
        /// Not a project write: the revision and history are untouched.
        AnalysisAdd {
            /// The pooled asset the transcript belongs to.
            asset: u32,
            /// Timed words, in source order.
            words: Vec<Word>,
        } = "analysis.add";
        /// Run a subject detector over one source window and store its
        /// product. Not a project write: the revision and history are
        /// untouched. `analyzer` names a key from `NILE_ANALYZER_ALLOW` (or
        /// `bundled`); a path is refused.
        AnalysisDetect {
            /// The pooled asset to sample.
            asset: u32,
            /// Source start; absent means zero.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            start: Option<Seconds>,
            /// Source window length; absent means from `start` to the media end.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            duration: Option<Seconds>,
            /// Sampling rate; absent uses the asset's frame rate.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            fps: Option<Seconds>,
            /// Sample width in pixels; pass with `height` (default 64×36).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            width: Option<u32>,
            /// Sample height in pixels; pass with `width`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            height: Option<u32>,
            /// Detector classes to find.
            labels: Vec<String>,
            /// Lowest confidence the product retains (0..=1; absent means 0).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            min_confidence: Option<f64>,
            /// Allowlist key naming the detector; absent or `bundled` runs the
            /// bundled colour-box test detector.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            analyzer: Option<String>,
        } = "analysis.detect";
        /// Run the audio-level analyzer over one source window and store its
        /// product. Not a project write.
        AnalysisAudio {
            /// The pooled asset to sample (it must have an audio stream).
            asset: u32,
            /// Source start; absent means zero.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            start: Option<Seconds>,
            /// Source window length; absent means from `start` to the media end.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            duration: Option<Seconds>,
            /// RMS/peak window length; absent means 0.1 s.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            window: Option<Seconds>,
            /// Sample rate; absent uses the asset's audio stream, else 48 kHz.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sample_rate: Option<u32>,
            /// Channels; absent uses the asset's audio stream, else mono.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            channels: Option<u16>,
            /// Allowlist key naming the analyzer; absent or `bundled` runs the
            /// bundled level analyzer.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            analyzer: Option<String>,
        } = "analysis.audio";
        /// Run an allowlisted analyzer's own task over one source window and
        /// store the product it writes. nile does not interpret the payload;
        /// the analyzer advertises `task` in its handshake. Not a project
        /// write.
        AnalysisRun {
            /// The pooled asset to sample.
            asset: u32,
            /// Which sampler to use: `frames` or `audio`.
            input: String,
            /// Source start; absent means zero.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            start: Option<Seconds>,
            /// Source window length; absent means from `start` to the media end.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            duration: Option<Seconds>,
            /// Frame sampling rate; frames input only.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            fps: Option<Seconds>,
            /// Sample width in pixels; frames input only (default 64×36).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            width: Option<u32>,
            /// Sample height in pixels; frames input only.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            height: Option<u32>,
            /// Audio sample rate; audio input only.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sample_rate: Option<u32>,
            /// Audio channels; audio input only.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            channels: Option<u16>,
            /// Audio analysis window length; audio input only. The host sends
            /// the normalized per-channel sample count to the analyzer.
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            window: Option<Seconds>,
            /// The task name the analyzer advertises (`clip.frame_stats`).
            task: String,
            /// Opaque analyzer parameters; absent means `{}`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            params: Option<Value>,
            /// Allowlist key naming the analyzer; it must be external
            /// (`bundled` is refused: nile's child has no expert tasks).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            analyzer: Option<String>,
        } = "analysis.run";
        /// List stored transcripts and/or analyzer products. A read: no
        /// revision bump, save, history entry or event.
        AnalysisList {
            /// Restrict the listing to one family; absent lists both.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            kind: Option<AnalysisKind>,
        } = "analysis.list";
        /// Read one stored transcript or product by its content address. A
        /// read; a malformed or unknown address is invalid params.
        AnalysisGet {
            /// A `t1-…` transcript or `a1-…` product address.
            hash: String,
        } = "analysis.get";
        /// Queue a durable export. The server snapshots the project at
        /// `base_revision` and renders that snapshot; the live document may
        /// move on. `output` must be absolute (the server's cwd is its own).
        JobSubmit {
            /// The revision to snapshot for the render (the CAS token).
            base_revision: u64,
            /// Absolute output path on the server's filesystem.
            output: PathBuf,
            /// The sequence the snapshot renders.
            sequence: u32,
            /// Export preset and settings; absent uses the default.
            #[serde(default)]
            export: JobExport,
        } = "job.submit";
        /// Every durable job, oldest first, plus the live project revision.
        JobList = "job.list";
        /// One job by id.
        JobGet {
            /// The job id, as returned by `job.submit`/`job.list` (not an
            /// array index).
            id: u64,
        } = "job.get";
        /// Cancel a queued job, or kill the running export. A terminal job is
        /// invalid params.
        JobCancel {
            /// The job id, as returned by `job.submit`/`job.list` (not an
            /// array index).
            id: u64,
        } = "job.cancel";
        /// Delete a **terminal** job's record and snapshot. Queued/running
        /// jobs are refused; the removed record is returned.
        JobRemove {
            /// The job id, as returned by `job.submit`/`job.list` (not an
            /// array index).
            id: u64,
        } = "job.remove";
        /// Retention: delete terminal jobs beyond the newest `keep` and, when
        /// `older_than_days` is set, older than that window. Queued/running
        /// jobs are never candidates. Returns the removed ids, oldest first.
        JobPrune {
            /// How many of the newest terminal jobs to retain.
            keep: u64,
            /// Also require a job's finish/creation time to be older than
            /// this many 86 400-second days.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            older_than_days: Option<u64>,
        } = "job.prune";
        /// Proposed expert edits, newest id last. A read that changes
        /// nothing; `sequence` filters to one target.
        IntentList {
            /// Restrict the list to intents targeting this sequence.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u32>,
        } = "intent.list";
        /// One stored intent by id. A read.
        IntentGet {
            /// The intent id, from `intent.list` (never an array index).
            id: u64,
        } = "intent.get";
        /// Store an expert's proposal for human approval. Not a project
        /// write: the revision, history and playhead are untouched.
        IntentPropose {
            /// Expert name (`clip`, `course`, …).
            expert: String,
            /// Expert version, recorded as `Agent("<name>/<version>")`.
            expert_version: String,
            /// Target sequence; zero is allowed only with a create plan.
            sequence: u32,
            /// Short human title.
            title: String,
            /// Why the intent exists; the human-facing brief.
            #[serde(default)]
            brief: String,
            /// Source/timeline ranges the intent claims to touch.
            #[serde(default)]
            scope: IntentScope,
            /// Optional sequence creation/derivation, applied before actions.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence_plan: Option<IntentSequence>,
            /// Opaque expert JSON, capped by the store.
            #[serde(default, skip_serializing_if = "Value::is_null")]
            payload: Value,
            /// Compiled catalog actions, applied as one undo batch.
            #[serde(default)]
            actions: Vec<Action>,
            /// Expectations to attach when applied.
            #[serde(default)]
            expectations: Vec<IntentExpectation>,
            /// Files the expert produced, relative to its workspace.
            #[serde(default)]
            artifacts: Vec<ArtifactRef>,
            /// The project revision the proposal was built against.
            base_revision: u64,
        } = "intent.propose";
        /// Simulate an intent's sequence plan and actions against the live
        /// project. A read: no save, revision bump, history entry or event.
        IntentPreview {
            /// The intent to simulate.
            id: u64,
        } = "intent.preview";
        /// Approve an intent. Only a human actor may; agents are refused.
        IntentApprove {
            /// The intent to approve.
            id: u64,
            /// The trust-based actor claim; `Agent` is refused.
            by: Actor,
        } = "intent.approve";
        /// Skip approval under the policy. A human may skip when the policy
        /// allows it; a policy actor must name a configured, matching policy.
        IntentSkip {
            /// The intent to skip.
            id: u64,
            /// The trust-based actor claim; `Agent` is refused.
            by: Actor,
            /// Named policy id (required when `by` is `Policy`).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            policy: Option<String>,
            /// Why approval was skipped.
            #[serde(default)]
            reason: String,
        } = "intent.skip";
        /// Reject an intent. Only a human actor may.
        IntentReject {
            /// The intent to reject.
            id: u64,
            /// The trust-based actor claim; `Agent` is refused.
            by: Actor,
            /// Why it was rejected.
            #[serde(default)]
            reason: String,
        } = "intent.reject";
        /// Apply an approved/skipped intent as one undo batch. The only
        /// intent call that writes the project, guarded by CAS.
        IntentApply {
            /// The intent to apply.
            id: u64,
            /// The revision the caller applies against (the CAS token).
            base_revision: u64,
        } = "intent.apply";
    }
}

impl Call {
    /// The `params` half of the request. A null result means a unit call
    /// (`project.show`, `hello`), whose params are omitted on the wire.
    ///
    /// Fails only if an action carries a non-finite float, which
    /// `serde_json` cannot represent — the same boundary the project file
    /// already rejects.
    pub fn params(&self) -> Result<Value, serde_json::Error> {
        let mut encoded = serde_json::to_value(self)?;
        Ok(match encoded.as_object_mut() {
            Some(object) => object.remove("params").unwrap_or(Value::Null),
            None => Value::Null,
        })
    }

    /// Decode a wire method + params into the typed call. [`METHODS`] is
    /// generated from the same list as the enum, so this is the one place
    /// that knows the catalog's string names.
    pub fn decode(method: &str, params: Value) -> Result<Self, RpcError> {
        if !METHODS.contains(&method) {
            return Err(RpcError::method_not_found(method));
        }
        // Struct variants need a content field even when every field is
        // optional, so null/omitted params becomes `{}` for the first try.
        // Unit variants need the content omitted instead, so retry without it.
        let empty = params.is_null() || params.as_object().is_some_and(|o| o.is_empty());
        let encoded = if params.is_null() {
            serde_json::json!({ "method": method, "params": {} })
        } else {
            serde_json::json!({ "method": method, "params": params })
        };
        match serde_json::from_value(encoded) {
            Ok(call) => Ok(call),
            Err(first) => {
                if empty
                    && let Ok(call) =
                        serde_json::from_value(serde_json::json!({ "method": method }))
                {
                    return Ok(call);
                }
                Err(RpcError::invalid_params(first.to_string()))
            }
        }
    }
}

/// Protocol and build metadata returned by `hello`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    /// [`PROTOCOL_VERSION`] of the server.
    pub protocol: u32,
    /// The `nile.json` version this build reads.
    pub project_version: u32,
    /// The document's current model revision.
    pub revision: u64,
    /// The active sequence's undo depth.
    pub depth: u64,
    /// The active sequence id.
    pub active: u32,
    /// Every method this server serves, from the generated [`METHODS`].
    pub methods: Vec<String>,
}

impl Hello {
    /// Build the `hello` reply for a live document at `revision` with undo
    /// depth `depth` and active sequence `active`.
    pub fn new(revision: u64, depth: u64, active: u32) -> Self {
        Self {
            protocol: PROTOCOL_VERSION,
            project_version: nle_core::project::PROJECT_VERSION,
            revision,
            depth,
            active,
            methods: METHODS.iter().map(|m| (*m).to_string()).collect(),
        }
    }
}

/// What a successful call returns.
///
/// The variants are deliberately few: `Outcome` is shared by preview, apply,
/// undo and redo because they all report the same shape, and the server
/// checks that the kind fits the method before writing it.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    /// The whole project document.
    Project(Project),
    /// Protocol and build metadata.
    Hello(Hello),
    /// A printable EDL, composite or one track's.
    Edl(String),
    /// The result of an edit, undo, redo or preview.
    Outcome(Outcome),
    /// Every sequence plus the active id.
    Sequences(SequenceList),
    /// One affected sequence.
    Sequence(SequenceReply),
    /// The media pool, or the assets an add affected.
    Media(MediaList),
    /// One sequence's annotations.
    Annotations(AnnotationList),
    /// A render-report check.
    Checks(CheckReport),
    /// The content address of a stored transcript or analyzer product.
    Analysis(AnalysisHash),
    /// Stored transcripts and/or products, summarized.
    AnalysisList(AnalysisListReply),
    /// One stored transcript or product.
    AnalysisRecord(AnalysisRecord),
    /// A non-writing preview of an action batch.
    Preview(Preview),
    /// Where the playhead landed.
    Playhead(PlayheadReply),
    /// One durable job.
    Job(JobRecord),
    /// Every durable job plus the live revision.
    Jobs(JobList),
    /// The terminal jobs a prune pass removed.
    Pruned(JobPruneReply),
    /// One sequence's read-only undo/redo log.
    History(HistoryList),
    /// Stored intent summaries, newest id last.
    Intents(IntentListReply),
    /// One stored intent, after a read or lifecycle transition.
    Intent(Intent),
    /// The intent plus the outcome of applying it.
    IntentApply(IntentApplied),
}

impl Reply {
    /// The reply's kind name, used in the unexpected-reply error and the
    /// server's wrong-kind internal error.
    pub fn kind(&self) -> &'static str {
        match self {
            Reply::Project(_) => "project",
            Reply::Hello(_) => "hello",
            Reply::Edl(_) => "edl",
            Reply::Outcome(_) => "outcome",
            Reply::Sequences(_) => "sequences",
            Reply::Sequence(_) => "sequence",
            Reply::Media(_) => "media",
            Reply::Annotations(_) => "annotations",
            Reply::Checks(_) => "checks",
            Reply::Analysis(_) => "analysis",
            Reply::AnalysisList(_) => "analysis list",
            Reply::AnalysisRecord(_) => "analysis record",
            Reply::Preview(_) => "preview",
            Reply::Playhead(_) => "playhead",
            Reply::Job(_) => "job",
            Reply::Jobs(_) => "jobs",
            Reply::Pruned(_) => "pruned",
            Reply::History(_) => "history",
            Reply::Intents(_) => "intents",
            Reply::Intent(_) => "intent",
            Reply::IntentApply(_) => "intent apply",
        }
    }

    /// Serialize just the `result` payload, refusing a handler that returned
    /// the wrong kind for `call` (a server bug, reported as internal).
    pub fn encode(self, call: &Call) -> Result<Value, RpcError> {
        match (self, call) {
            (Reply::Project(project), Call::ProjectShow) => serde_json::to_value(project)
                .map_err(|e| RpcError::internal(format!("project is not serializable: {e}"))),
            (Reply::Hello(hello), Call::Hello) => serde_json::to_value(hello)
                .map_err(|e| RpcError::internal(format!("hello is not serializable: {e}"))),
            (Reply::Edl(text), Call::TimelineEdl { .. }) => Ok(Value::String(text)),
            (Reply::Sequences(list), Call::SequenceList) => serde_json::to_value(list)
                .map_err(|e| RpcError::internal(format!("sequence list is not serializable: {e}"))),
            (
                Reply::Sequence(sequence),
                Call::SequenceUse { .. }
                | Call::SequenceAdd { .. }
                | Call::SequenceDerive { .. }
                | Call::SequenceRegenerate { .. }
                | Call::SequenceAudio { .. }
                | Call::SequencePreset { .. }
                | Call::SequenceFit { .. },
            ) => serde_json::to_value(sequence).map_err(|e| {
                RpcError::internal(format!("sequence reply is not serializable: {e}"))
            }),
            (Reply::Media(media), Call::MediaList | Call::MediaAdd { .. }) => {
                serde_json::to_value(media).map_err(|e| {
                    RpcError::internal(format!("media reply is not serializable: {e}"))
                })
            }
            (Reply::Annotations(list), Call::AnnotationList { .. }) => serde_json::to_value(list)
                .map_err(|e| {
                    RpcError::internal(format!("annotation reply is not serializable: {e}"))
                }),
            (Reply::Checks(checks), Call::AnnotationCheck { .. }) => serde_json::to_value(checks)
                .map_err(|e| RpcError::internal(format!("check report is not serializable: {e}"))),
            (
                Reply::Analysis(hash),
                Call::AnalysisAdd { .. }
                | Call::AnalysisDetect { .. }
                | Call::AnalysisAudio { .. }
                | Call::AnalysisRun { .. },
            ) => serde_json::to_value(hash)
                .map_err(|e| RpcError::internal(format!("analysis hash is not serializable: {e}"))),
            (Reply::AnalysisList(list), Call::AnalysisList { .. }) => serde_json::to_value(list)
                .map_err(|e| RpcError::internal(format!("analysis list is not serializable: {e}"))),
            (Reply::AnalysisRecord(record), Call::AnalysisGet { .. }) => {
                serde_json::to_value(record).map_err(|e| {
                    RpcError::internal(format!("analysis record is not serializable: {e}"))
                })
            }
            (Reply::Playhead(at), Call::PlayheadSet { .. }) => {
                serde_json::to_value(at).map_err(|e| {
                    RpcError::internal(format!("playhead reply is not serializable: {e}"))
                })
            }
            (Reply::Preview(preview), Call::ActionPreview { .. } | Call::IntentPreview { .. }) => {
                serde_json::to_value(preview)
                    .map_err(|e| RpcError::internal(format!("preview is not serializable: {e}")))
            }
            (
                Reply::Job(job),
                Call::JobSubmit { .. }
                | Call::JobGet { .. }
                | Call::JobCancel { .. }
                | Call::JobRemove { .. },
            ) => serde_json::to_value(job)
                .map_err(|e| RpcError::internal(format!("job is not serializable: {e}"))),
            (Reply::Jobs(jobs), Call::JobList) => serde_json::to_value(jobs)
                .map_err(|e| RpcError::internal(format!("job list is not serializable: {e}"))),
            (Reply::Pruned(pruned), Call::JobPrune { .. }) => serde_json::to_value(pruned)
                .map_err(|e| RpcError::internal(format!("prune reply is not serializable: {e}"))),
            (Reply::History(list), Call::HistoryList { .. }) => serde_json::to_value(list)
                .map_err(|e| RpcError::internal(format!("history reply is not serializable: {e}"))),
            (Reply::Intents(list), Call::IntentList { .. }) => serde_json::to_value(list)
                .map_err(|e| RpcError::internal(format!("intent list is not serializable: {e}"))),
            (
                Reply::Intent(intent),
                Call::IntentGet { .. }
                | Call::IntentPropose { .. }
                | Call::IntentApprove { .. }
                | Call::IntentSkip { .. }
                | Call::IntentReject { .. },
            ) => serde_json::to_value(intent)
                .map_err(|e| RpcError::internal(format!("intent is not serializable: {e}"))),
            (Reply::IntentApply(applied), Call::IntentApply { .. }) => {
                serde_json::to_value(applied).map_err(|e| {
                    RpcError::internal(format!("intent apply reply is not serializable: {e}"))
                })
            }
            (
                Reply::Outcome(outcome),
                Call::ActionApply { .. } | Call::Undo { .. } | Call::Redo { .. },
            ) => serde_json::to_value(outcome)
                .map_err(|e| RpcError::internal(format!("outcome is not serializable: {e}"))),
            (reply, call) => Err(RpcError::internal(format!(
                "handler returned a {} reply for {}",
                reply.kind(),
                call.method()
            ))),
        }
    }

    /// Decode a `result` payload for `call`. The method decides the shape,
    /// so a client never has to guess what a bare JSON value means.
    pub fn decode(call: &Call, result: Value) -> Result<Self, serde_json::Error> {
        match call {
            Call::ProjectShow => serde_json::from_value(result).map(Reply::Project),
            Call::Hello => serde_json::from_value(result).map(Reply::Hello),
            Call::TimelineEdl { .. } => serde_json::from_value(result).map(Reply::Edl),
            Call::SequenceList => serde_json::from_value(result).map(Reply::Sequences),
            Call::SequenceUse { .. }
            | Call::SequenceAdd { .. }
            | Call::SequenceDerive { .. }
            | Call::SequenceRegenerate { .. }
            | Call::SequenceAudio { .. }
            | Call::SequencePreset { .. }
            | Call::SequenceFit { .. } => serde_json::from_value(result).map(Reply::Sequence),
            Call::MediaList | Call::MediaAdd { .. } => {
                serde_json::from_value(result).map(Reply::Media)
            }
            Call::AnnotationList { .. } => serde_json::from_value(result).map(Reply::Annotations),
            Call::AnnotationCheck { .. } => serde_json::from_value(result).map(Reply::Checks),
            Call::AnalysisAdd { .. }
            | Call::AnalysisDetect { .. }
            | Call::AnalysisAudio { .. }
            | Call::AnalysisRun { .. } => serde_json::from_value(result).map(Reply::Analysis),
            Call::AnalysisList { .. } => serde_json::from_value(result).map(Reply::AnalysisList),
            Call::AnalysisGet { .. } => serde_json::from_value(result).map(Reply::AnalysisRecord),
            Call::PlayheadSet { .. } => serde_json::from_value(result).map(Reply::Playhead),
            Call::ActionPreview { .. } | Call::IntentPreview { .. } => {
                serde_json::from_value(result).map(Reply::Preview)
            }
            Call::IntentList { .. } => serde_json::from_value(result).map(Reply::Intents),
            Call::IntentGet { .. }
            | Call::IntentPropose { .. }
            | Call::IntentApprove { .. }
            | Call::IntentSkip { .. }
            | Call::IntentReject { .. } => serde_json::from_value(result).map(Reply::Intent),
            Call::IntentApply { .. } => serde_json::from_value(result).map(Reply::IntentApply),
            Call::JobSubmit { .. }
            | Call::JobGet { .. }
            | Call::JobCancel { .. }
            | Call::JobRemove { .. } => serde_json::from_value(result).map(Reply::Job),
            Call::JobList => serde_json::from_value(result).map(Reply::Jobs),
            Call::JobPrune { .. } => serde_json::from_value(result).map(Reply::Pruned),
            Call::HistoryList { .. } => serde_json::from_value(result).map(Reply::History),
            Call::ActionApply { .. } | Call::Undo { .. } | Call::Redo { .. } => {
                serde_json::from_value(result).map(Reply::Outcome)
            }
        }
    }
}

/// The common result of a mutating (or previewing) call.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Outcome {
    /// The document revision after the call. A preview reports the current
    /// revision: it did not change anything.
    pub revision: u64,
    /// The active sequence's undo depth after the call.
    pub depth: u64,
    /// The notice the action would show in the TUI message line.
    pub desc: String,
    /// Whether the model changed. `false` for a yank or a refused no-op.
    pub changed: bool,
    /// Exact timeline position the playhead should land on, when the action
    /// specified one. Rational seconds, like `playhead` events — one unit on
    /// the wire.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub playhead: Option<Seconds>,
}

/// Notes and markers for one sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnnotationList {
    /// The sequence these annotations belong to.
    pub sequence: u32,
    /// Every annotation on that sequence, in project order.
    pub annotations: Vec<Annotation>,
}

/// One sequence's undo/redo log, as `history.list` reports it. Entries are
/// newest applied first, then the redo stack in redo order; `depth` is the
/// number still applied.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct HistoryList {
    /// The sequence the log belongs to.
    pub sequence: u32,
    /// The applied stack's depth (entries that undo would step through).
    pub depth: u64,
    /// Every applied entry, then every redo entry.
    pub entries: Vec<HistoryEntry>,
}

/// The content address returned by `analysis.add`/`detect`/`audio`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisHash {
    /// The content-address hash (`t1-…` or `a1-…`).
    pub hash: String,
}

/// Which stored analysis family a listing or a summary names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnalysisKind {
    /// A words transcript (`t1-…`).
    Transcript,
    /// An analyzer product (`a1-…`).
    Product,
}

/// One stored record as `analysis.list` reports it. The summary carries the
/// address and the facts a client needs to choose one; `analysis.get` loads
/// the typed payload.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnalysisSummary {
    /// A words transcript.
    Transcript {
        /// The `t1-…` address.
        hash: String,
        /// The asset the source times belong to.
        asset: u32,
        /// How many words the transcript holds.
        words: u64,
    },
    /// An analyzer product.
    Product {
        /// The `a1-…` address.
        hash: String,
        /// Which analyzer produced the product, and its version.
        analyzer: AnalyzerInfo,
        /// Product schema version.
        version: u32,
        /// Sampler version recorded in the product.
        sample_version: u32,
        /// The result family.
        result: ProductKind,
        /// The external result's schema, when the result is opaque.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        schema: Option<String>,
        /// Per-frame results, for a frame-shaped product.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        frames: Option<u64>,
        /// Per-window results, for an audio product.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        windows: Option<u64>,
    },
}

impl From<TranscriptSummary> for AnalysisSummary {
    fn from(summary: TranscriptSummary) -> Self {
        Self::Transcript {
            hash: summary.hash,
            asset: summary.asset,
            words: summary.words,
        }
    }
}

impl From<ProductSummary> for AnalysisSummary {
    fn from(summary: ProductSummary) -> Self {
        Self::Product {
            hash: summary.hash,
            analyzer: summary.analyzer,
            version: summary.version,
            sample_version: summary.sample_version,
            result: summary.result,
            schema: summary.schema,
            frames: summary.frames,
            windows: summary.windows,
        }
    }
}

/// `analysis.list` result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AnalysisListReply {
    /// Every stored record the request's `kind` selected, by address.
    pub items: Vec<AnalysisSummary>,
}

/// `analysis.get` result: the family tag and the typed record it names.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AnalysisRecord {
    /// A words transcript.
    Transcript {
        /// The `t1-…` address the record was read from.
        hash: String,
        /// The validated transcript.
        transcript: Transcript,
    },
    /// An analyzer product.
    Product {
        /// The `a1-…` address the record was read from.
        hash: String,
        /// The validated product. Boxed so a product payload does not make
        /// every `Reply` carry the larger variant's footprint.
        product: Box<AnalysisProduct>,
    },
}

impl AnnotationList {
    /// Collect the annotations for `sequence` from `project`.
    pub fn of(project: &Project, sequence: u32) -> Self {
        Self {
            sequence,
            annotations: project
                .annotations
                .iter()
                .filter(|annotation| annotation.sequence == sequence)
                .cloned()
                .collect(),
        }
    }
}

/// Where a sequence came from, as a summary reports it. The model's
/// [`nle_core::SequenceOrigin`] also carries the derive `spec`; a summary
/// names only the source, because the spec is model state a client reads from
/// `project.show`, not something it needs to display "from #N".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SequenceOriginSummary {
    /// Created directly, not derived from another sequence.
    #[default]
    Root,
    /// A snapshot copied from another sequence.
    Derived {
        /// Id of the sequence this one was derived from.
        from: u32,
    },
    /// An origin kind this build does not know (a newer peer added one).
    /// Decoding it as unknown keeps the rest of the summary readable instead
    /// of failing the whole reply.
    #[serde(other)]
    Unknown,
}

impl SequenceOriginSummary {
    /// The summary form of a model [`nle_core::SequenceOrigin`]; the spec is
    /// deliberately dropped.
    pub fn of(origin: &nle_core::SequenceOrigin) -> Self {
        match origin {
            nle_core::SequenceOrigin::Root => Self::Root,
            nle_core::SequenceOrigin::Derived { from, .. } => Self::Derived { from: *from },
        }
    }
}

/// One sequence as the protocol reports it. `active` lives on the enclosing
/// list/reply: exactly one sequence is the session's edit scope.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceSummary {
    /// The sequence id, from `sequence.list` — not an array index.
    pub id: u32,
    /// The display name.
    pub name: String,
    /// Root or a snapshot of another sequence; missing reads as root.
    #[serde(default)]
    pub origin: SequenceOriginSummary,
    /// Manual edits since the last (re)generation. Regeneration of a derived
    /// sequence refuses a non-zero count unless forced; missing reads as 0.
    #[serde(default)]
    pub manual_edits: u64,
    /// The sequence's frame rate; absent means this sequence has none yet
    /// (it stays `None` until the first clip sets it). There is no
    /// project-level default: the 30 fps a client may display is a
    /// presentation fallback, not a stored rate.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub fps: Option<Seconds>,
    /// Picture settings; absent means this sequence has no output canvas yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub video: Option<VideoSettings>,
    /// Loudness/fade treatment of the mixed programme.
    #[serde(default)]
    pub audio: AudioSettings,
    /// The sequence's default export tier; missing reads as balanced.
    #[serde(default)]
    pub preset: ExportPreset,
    /// How clips are fitted to the canvas; missing reads as stretch.
    #[serde(default)]
    pub fit: Fit,
    /// The sequence's playhead, in exact rational seconds.
    #[serde(with = "nle_core::time::rational_ser")]
    pub playhead: Seconds,
    /// Clips across every track, not gaps or transitions.
    pub clips: usize,
}

impl SequenceSummary {
    /// Summarize `sequence` for the wire.
    pub fn of(sequence: &Sequence) -> Self {
        let clips = sequence
            .timeline
            .tracks
            .iter()
            .flat_map(|track| track.segments.iter())
            .filter(|segment| matches!(segment, nle_core::timeline::Segment::Clip(_)))
            .count();
        Self {
            id: sequence.id,
            name: sequence.name.clone(),
            origin: SequenceOriginSummary::of(&sequence.origin),
            manual_edits: sequence.manual_edits,
            fps: sequence.fps,
            video: sequence.video.clone(),
            audio: sequence.audio,
            preset: sequence.export_preset,
            fit: sequence.fit,
            playhead: sequence.playhead,
            clips,
        }
    }
}

/// `sequence.list` result: every sequence plus the active id.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceList {
    /// The project revision when the list was taken.
    pub revision: u64,
    /// The active sequence id.
    pub active: u32,
    /// Every sequence, in project order.
    pub sequences: Vec<SequenceSummary>,
}

impl SequenceList {
    /// Snapshot every sequence and the active id from `project`.
    pub fn of(project: &Project) -> Self {
        Self {
            revision: project.revision,
            active: project.active_id(),
            sequences: project.sequences.iter().map(SequenceSummary::of).collect(),
        }
    }
}

/// `sequence.use` / `sequence.add` / `sequence.derive` result: the affected
/// sequence and the active id after the call (add/derive do not switch; a use
/// does).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SequenceReply {
    /// The project revision after the call.
    pub revision: u64,
    /// The active sequence id after the call.
    pub active: u32,
    /// The sequence the call affected.
    pub sequence: SequenceSummary,
}

/// One place an asset is used. Segment ids are only unique within a sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaUsage {
    /// The sequence id, from `sequence.list` — not an array index.
    pub sequence: u32,
    /// A clip or transition id, as stored in that sequence.
    pub segment: u32,
}

/// One pooled asset as the protocol reports it. `used_by` spans every
/// sequence and includes both clips and transition sources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaAsset {
    /// The pooled asset id.
    pub id: u32,
    /// The asset's stored path.
    pub path: PathBuf,
    /// Probed duration; absent when the probe could not measure it.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub duration: Option<Seconds>,
    /// Probed picture width in pixels; absent when there is no video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// Probed picture height in pixels; absent when there is no video.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// Probed frame rate; absent when the probe could not measure it.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub fps: Option<Seconds>,
    /// Whether the asset has an audio stream.
    pub audio: bool,
    /// Every place the asset is used, across sequences.
    pub used_by: Vec<MediaUsage>,
}

/// The pool after `media.list`, or the affected assets after `media.add`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MediaList {
    /// The project revision after the call.
    pub revision: u64,
    /// The assets the call reports.
    pub assets: Vec<MediaAsset>,
}

/// `action.preview` result: the would-be outcome, a structural diff and the
/// clamp warnings a real apply would have to repair. The outcome fields are
/// flattened, so the JSON stays the same flat shape as before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    /// The outcome the batch would produce.
    #[serde(flatten)]
    pub outcome: Outcome,
    /// The structural project diff the batch would make.
    pub diff: ProjectDiff,
    /// Clamp repairs a real apply would have to make.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
}

/// `playhead.set` result: where the cursor landed and the session metadata.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlayheadReply {
    /// The project revision after the call.
    pub revision: u64,
    /// The active sequence's undo depth.
    pub depth: u64,
    /// Where the playhead landed, in exact rational seconds.
    #[serde(with = "nle_core::time::rational_ser")]
    pub at: Seconds,
}

/// `job.list` result. Jobs are server state, not model state: `revision` is
/// the live project revision purely so a client can correlate the two.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct JobList {
    /// The live project revision.
    pub revision: u64,
    /// Every durable job, oldest first.
    pub jobs: Vec<JobRecord>,
}

impl JobList {
    /// Build a `job.list` reply.
    pub fn new(revision: u64, jobs: Vec<JobRecord>) -> Self {
        Self { revision, jobs }
    }
}

/// `job.prune` result: the terminal job ids the server deleted, oldest first,
/// plus any it could not delete (the pass continues past a failure).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPruneReply {
    /// The terminal job ids deleted, oldest first.
    pub removed: Vec<u64>,
    /// Terminal jobs whose directory could not be deleted, with the reason.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failed: Vec<JobPruneFailure>,
}

/// One terminal job a prune pass could not delete.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPruneFailure {
    /// The job id.
    pub id: u64,
    /// Why its directory could not be deleted.
    pub error: String,
}

/// `intent.apply` result: the applied intent plus the edit's outcome.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IntentApplied {
    /// The intent, now `applied`.
    pub intent: Intent,
    /// The project edit's outcome fields.
    #[serde(flatten)]
    pub outcome: Outcome,
}
