use super::*;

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
    /// This connection's server-issued id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client: Option<u64>,
    /// The client that last filled the yank register, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub register_owner: Option<u64>,
    /// The client that last moved the shared playhead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub anchor_owner: Option<u64>,
    /// Why the server is read-only, when a save or panic poisoned it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_only: Option<String>,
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
            client: None,
            register_owner: None,
            anchor_owner: None,
            read_only: None,
        }
    }

    /// Attach the live connection ownership and poison state. All four are
    /// session state, not model state, so they stay out of `project.show`.
    pub fn with_ownership(
        mut self,
        client: Option<u64>,
        register_owner: Option<u64>,
        anchor_owner: Option<u64>,
        read_only: Option<String>,
    ) -> Self {
        self.client = client;
        self.register_owner = register_owner;
        self.anchor_owner = anchor_owner;
        self.read_only = read_only;
        self
    }
}

/// What a successful call returns.
///
/// The variants are deliberately few: `Outcome` is shared by preview, apply,
/// undo and redo because they all report the same shape, and the server
/// checks that the kind fits the method before writing it.
// The reply DTO is decoded per call and never stored in bulk. `IntentApply`
// is boxed because its payload is much larger than the others; boxing the
// sized `Preview`/`Outcome` too would add derefs to every client match for no
// runtime benefit, so the remaining size spread is allowed.
#[allow(clippy::large_enum_variant)]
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
    /// A stored transcription and its optional turns path.
    Transcribe(TranscribeReply),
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
    IntentApply(Box<IntentApplied>),
    /// A cached bounded contact sheet and its cell map.
    LookSheet(crate::perception::LookSheetReply),
    /// A bounded transcript/silence slice.
    Transcript(nle_core::perceive::TranscriptSlice),
    /// A bounded loudness/silence slice.
    Levels(nle_core::perceive::AudioLevelSlice),
    /// The named expectation catalog.
    Catalog(crate::perception::ExpectationCatalogReply),
    /// One deterministic catalog check verdict.
    ExpectationCheck(nle_core::expect::CatalogVerdict),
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
            Reply::Transcribe(_) => "transcribe",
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
            Reply::LookSheet(_) => "look sheet",
            Reply::Transcript(_) => "transcript slice",
            Reply::Levels(_) => "level slice",
            Reply::Catalog(_) => "expectation catalog",
            Reply::ExpectationCheck(_) => "expectation check",
        }
    }

    /// Serialize just the `result` payload, refusing a handler that returned
    /// the wrong kind for `call` (a server bug, reported as internal).
    pub fn encode(self, call: &Call) -> Result<Value, RpcError> {
        if let Some(result) = encode_perception(&self, call) {
            return result;
        }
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
                | Call::SequenceFit { .. }
                | Call::SequenceAudioSource { .. },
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
            (Reply::Transcribe(reply), Call::Transcribe { .. }) => serde_json::to_value(reply)
                .map_err(|e| {
                    RpcError::internal(format!("transcribe reply is not serializable: {e}"))
                }),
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
                | Call::IntentReject { .. }
                | Call::IntentAnnotate { .. },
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
            | Call::SequenceFit { .. }
            | Call::SequenceAudioSource { .. } => {
                serde_json::from_value(result).map(Reply::Sequence)
            }
            Call::MediaList | Call::MediaAdd { .. } => {
                serde_json::from_value(result).map(Reply::Media)
            }
            Call::AnnotationList { .. } => serde_json::from_value(result).map(Reply::Annotations),
            Call::AnnotationCheck { .. } => serde_json::from_value(result).map(Reply::Checks),
            Call::AnalysisAdd { .. }
            | Call::AnalysisDetect { .. }
            | Call::AnalysisAudio { .. }
            | Call::AnalysisRun { .. } => serde_json::from_value(result).map(Reply::Analysis),
            Call::Transcribe { .. } => serde_json::from_value(result).map(Reply::Transcribe),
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
            | Call::IntentReject { .. }
            | Call::IntentAnnotate { .. } => serde_json::from_value(result).map(Reply::Intent),
            Call::IntentApply { .. } => {
                serde_json::from_value(result).map(|applied| Reply::IntentApply(Box::new(applied)))
            }
            Call::LookSheet { .. } => serde_json::from_value(result).map(Reply::LookSheet),
            Call::ListenTranscript { .. } => serde_json::from_value(result).map(Reply::Transcript),
            Call::ListenLevels { .. } => serde_json::from_value(result).map(Reply::Levels),
            Call::ExpectationCatalog => serde_json::from_value(result).map(Reply::Catalog),
            Call::ExpectationCheck { .. } => {
                serde_json::from_value(result).map(Reply::ExpectationCheck)
            }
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
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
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
    /// The structural change the call made (apply) or would make (preview).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diff: Option<nle_core::ProjectDiff>,
    /// Clamp repairs the apply had to make, or the preview predicts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    /// Segment ids created on the active sequence, in timeline order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub created: Vec<u32>,
    /// The anchor (`from`, else the stored playhead) the edit used.
    #[serde(
        default,
        with = "nle_core::time::rational_ser::opt",
        skip_serializing_if = "Option::is_none"
    )]
    pub anchor: Option<Seconds>,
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

fn encode_perception(reply: &Reply, call: &Call) -> Option<Result<Value, RpcError>> {
    let encoded = match (reply, call) {
        (Reply::LookSheet(reply), Call::LookSheet { .. }) => serde_json::to_value(reply),
        (Reply::Transcript(slice), Call::ListenTranscript { .. }) => serde_json::to_value(slice),
        (Reply::Levels(slice), Call::ListenLevels { .. }) => serde_json::to_value(slice),
        (Reply::Catalog(reply), Call::ExpectationCatalog) => serde_json::to_value(reply),
        (Reply::ExpectationCheck(verdict), Call::ExpectationCheck { .. }) => {
            serde_json::to_value(verdict)
        }
        _ => return None,
    };
    Some(encoded.map_err(|e| RpcError::internal(format!("reply is not serializable: {e}"))))
}
