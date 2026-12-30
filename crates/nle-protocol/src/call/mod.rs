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

use crate::replies::{
    AnalysisHash, IntentApplied, JobList, JobPruneReply, MediaUsage, PlayheadReply, Preview,
    TranscribeReply,
};
use std::path::PathBuf;

use nle_core::analysis::{
    AnalysisProduct, AnalyzerInfo, ProductKind, ProductSummary, Transcript, TranscriptSummary, Word,
};
use nle_core::expect::CatalogCheck;
use nle_core::jobs::{BatchId, ExportPreset, JobExport, JobRecord};
use nle_core::{
    Action, Actor, Annotation, ArtifactRef, AudioSettings, AudioSource, CanvasPreset, CheckReport,
    Fit, HistoryEntry, Intent, IntentExpectation, IntentScope, IntentSequence, IntentWork, Project,
    Seconds, TimeRange, VideoSettings,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::intent_summary::IntentListReply;
use crate::rpc::RpcError;
pub use crate::sequence_summary::{SequenceList, SequenceSummary};

/// The wire schema version, independent of the `nile.json` project version
/// and the crate version. Bump it for a breaking method, field, or unit
/// change. Additive methods and events stay on the current version;
/// `hello.methods` is the fine-grained capability list.
pub const PROTOCOL_VERSION: u32 = 6;

/// `#[serde(skip_serializing_if)]` for the additive `inherit` flags: an
/// explicit `false` stays off the wire, so an old golden call is unchanged.
fn is_false(value: &bool) -> bool {
    !*value
}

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
            /// Re-pin this export tier in the regenerated spec; absent keeps
            /// the recorded choice. Conflicts with `inherit`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            preset: Option<ExportPreset>,
            /// Clear the recorded pin and follow the source's tier; false
            /// keeps the recorded choice. Conflicts with `preset`.
            #[serde(default, skip_serializing_if = "is_false")]
            inherit: bool,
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
            /// The new default quality tier; absent only with `inherit: true`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            preset: Option<ExportPreset>,
            /// Drop an explicit derived tier and follow the source's; conflicts
            /// with `preset`.
            #[serde(default, skip_serializing_if = "is_false")]
            inherit: bool,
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
        /// Set where a sequence's sound comes from; a model write guarded by
        /// CAS.
        SequenceAudioSource {
            /// The revision the caller builds the change on (the CAS token).
            base_revision: u64,
            /// The sequence whose sound source changes.
            id: u32,
            /// `mix` (embedded video sound plus audio tracks) or `tracks`.
            source: AudioSource,
        } = "sequence.audio_source";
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
        /// Run the ASR/diarization sidecars over one audio source and store
        /// the words on the `asset` clock. Not a project write; the reply
        /// carries the transcript address and, with `diarize`, the turns path.
        Transcribe {
            /// The pooled video asset whose clock and duration the words use.
            asset: u32,
            /// A single audio file; exactly one of `audio`/`audio_group`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            audio: Option<PathBuf>,
            /// A media group concatenated on its own clock; exactly one of
            /// `audio`/`audio_group`.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            audio_group: Option<u32>,
            /// Source windows to decode in exact rational seconds; empty
            /// decodes the whole file.
            #[serde(default, skip_serializing_if = "Vec::is_empty")]
            ranges: Vec<TimeRange>,
            /// mlx-whisper model repo; absent uses the command default.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            model: Option<String>,
            /// Decoder initial-prompt terms.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            glossary: Option<String>,
            /// Spoken language code.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            language: Option<String>,
            /// Also run the Nemotron diarizer.
            #[serde(default)]
            diarize: bool,
            /// Turns JSONL path; absent uses the analysis default.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            diarization_out: Option<PathBuf>,
            /// Re-run even when a cached transcript/turns exist.
            #[serde(default)]
            force: bool,
        } = "transcribe";
        /// Render a bounded timeline contact sheet at exact times/cut points.
        LookSheet {
            /// Sequence to sample; absent means the active one.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u32>,
            /// Exact timeline times to sample (at most 12).
            #[serde(default, with = "nle_core::time::rational_ser::vec")]
            times: Vec<Seconds>,
            /// Include picture cut points from the sequence's video tracks.
            #[serde(default, skip_serializing_if = "is_false")]
            cuts: bool,
            /// Grid columns; absent picks a compact square-ish grid.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            columns: Option<u32>,
            /// Cell width in pixels (default 160, max 320).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            width: Option<u32>,
            /// Cell height in pixels (default derived 16:9, max 180).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            height: Option<u32>,
        } = "look.sheet";
        /// Read a bounded transcript/silence slice for one asset window.
        ListenTranscript {
            /// Pooled asset the source window belongs to.
            asset: u32,
            /// Transcript address; absent requires exactly one transcript for
            /// the asset.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            transcript: Option<String>,
            /// Source window start (default 0).
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            start: Option<Seconds>,
            /// Source window length (default asset end minus start).
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            duration: Option<Seconds>,
            /// Minimum silence gap (default 0.5s).
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            silence_min: Option<Seconds>,
            /// Word cap (default 200, max 500).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            max_words: Option<u32>,
        } = "listen.transcript";
        /// Read bounded audio-level/silence windows from one stored product.
        ListenLevels {
            /// Stored `a1-…` audio_levels product address.
            product: String,
            /// Source window start (default product start).
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            start: Option<Seconds>,
            /// Source window length (default product end).
            #[serde(
                default,
                with = "nle_core::time::rational_ser::opt",
                skip_serializing_if = "Option::is_none"
            )]
            duration: Option<Seconds>,
            /// Window cap (default 100, max 500).
            #[serde(default, skip_serializing_if = "Option::is_none")]
            max_windows: Option<u32>,
        } = "listen.levels";
        /// List the small named expectation catalog.
        ExpectationCatalog = "expectation.catalog";
        /// Evaluate one standalone catalog expectation deterministically.
        ExpectationCheck {
            /// The catalog check payload.
            check: CatalogCheck,
            /// Sequence to inspect; absent means the active one.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            sequence: Option<u32>,
        } = "expectation.check";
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
            /// Optional batch id/group; omitted for a standalone job.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            batch: Option<BatchId>,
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
            /// Restrict retention to jobs in this batch; omitted means all.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            batch: Option<BatchId>,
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
        /// Store an expert's proposal (which may apply directly). Not a project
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
            /// Optional second piece of work applied with the primary.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            alternate: Option<Box<IntentWork>>,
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
        /// Attach or clear a human reviewer note on an intent. Store-only:
        /// no project write, revision bump or event.
        IntentAnnotate {
            /// The intent to annotate.
            id: u64,
            /// The trust-based actor claim; `Agent` is refused.
            by: Actor,
            /// Reviewer note; empty clears it.
            #[serde(default)]
            note: String,
        } = "intent.annotate";
        /// Apply a proposed, approved or skipped intent as one undo batch. The
        /// only intent call that writes the project, guarded by CAS.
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

mod replies;

pub use replies::*;
