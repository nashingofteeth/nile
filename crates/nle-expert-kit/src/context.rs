//! The connected expert session: manifest, identity, workspace and client.
//!
//! [`ExpertContext`] is the only door an expert gets to nile. It checks the
//! manifest against `hello`, tracks the revision, and exposes the intent
//! lifecycle the expert may use: propose, read, preview and apply. Expert runs
//! apply directly; `--propose-only` is a client choice to stop before apply.

use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

use nle_core::analysis::Transcript;
use nle_core::expect::{CatalogCheck, CatalogVerdict};
use nle_core::perceive::{AudioLevelSlice, TranscriptSlice};
use nle_core::{Actor, Intent, Project, Seconds, Word};
use nle_protocol::{
    AnalysisKind, AnalysisListReply, AnalysisRecord, Call, Client, ClientError,
    ExpectationCatalogReply, Handler, Hello, IntentApplied, IntentListReply, LookSheetReply,
    MediaList, Outcome, Preview, Reply, SequenceList,
};

use crate::artifact::ArtifactStore;
use crate::case::CaseStore;
use crate::intent::IntentDraft;
use crate::manifest::{CapabilityError, Manifest, ManifestError};
use crate::store::StoreError;

/// Why connecting, refreshing or proposing failed.
#[derive(Debug, thiserror::Error)]
pub enum ContextError {
    /// The manifest itself is invalid.
    #[error(transparent)]
    Manifest(#[from] ManifestError),
    /// The server does not serve what the manifest requires.
    #[error(transparent)]
    Capability(#[from] CapabilityError),
    /// A protocol call failed.
    #[error(transparent)]
    Client(#[from] ClientError),
    /// An expert state directory could not be opened.
    #[error(transparent)]
    Store(#[from] StoreError),
    /// The project root or workspace is unusable.
    #[error("expert workspace {path}: {detail}")]
    Workspace {
        /// The path involved.
        path: PathBuf,
        /// The operating-system error.
        detail: String,
    },
    /// The `nile` process could not be spawned or was missing a pipe.
    #[error("spawning {program}: {detail}")]
    Spawn {
        /// The program attempted.
        program: String,
        /// The operating-system error.
        detail: String,
    },
    /// A call returned a reply kind the method does not produce.
    #[error("the server returned an unexpected {0} reply")]
    UnexpectedReply(&'static str),
}

/// One open expert session over a project.
///
/// Construct it with [`ExpertContext::connect`] for an existing reader and
/// writer, [`ExpertContext::spawn_stdio`] to start `nile serve --stdio`, or
/// [`ExpertContext::from_handler`] for an in-process test handler.
pub struct ExpertContext {
    manifest: Manifest,
    actor: Actor,
    project_root: PathBuf,
    workspace: PathBuf,
    revision: u64,
    hello: Hello,
    transport: Box<dyn Transport>,
    artifacts: ArtifactStore,
    cases: CaseStore,
    child: Option<Child>,
}

impl ExpertContext {
    /// Connect over a supplied reader and writer (typically a socket or a
    /// pipe pair), perform `hello`, and refuse a capability mismatch.
    pub fn connect<R, W>(
        manifest: Manifest,
        project_root: impl AsRef<Path>,
        reader: R,
        writer: W,
    ) -> Result<Self, ContextError>
    where
        R: BufRead + 'static,
        W: Write + 'static,
    {
        Self::build(
            manifest,
            project_root,
            Box::new(Client::new(Box::new(reader), Box::new(writer))),
        )
    }

    /// Spawn `nile serve --stdio` in the project root and connect to it.
    ///
    /// `NILE_BIN` overrides the binary (tests and unusual installs); the
    /// child is killed when the context is dropped. The project root must be
    /// the directory the CLI resolves, so stdin/stdout stay one connection.
    pub fn spawn_stdio(
        manifest: Manifest,
        project_root: impl AsRef<Path>,
    ) -> Result<Self, ContextError> {
        let program = std::env::var_os("NILE_BIN").unwrap_or_else(|| OsString::from("nile"));
        Self::spawn_stdio_with(manifest, project_root, program)
    }

    /// [`ExpertContext::spawn_stdio`] with an explicit `nile` program path.
    ///
    /// Tests use this instead of mutating the process environment: two
    /// parallel test binaries cannot race on `NILE_BIN`, and the caller can
    /// point at the workspace's built binary.
    pub fn spawn_stdio_with(
        manifest: Manifest,
        project_root: impl AsRef<Path>,
        program: impl AsRef<std::ffi::OsStr>,
    ) -> Result<Self, ContextError> {
        manifest.validate()?;
        let root =
            fs::canonicalize(project_root.as_ref()).map_err(|error| ContextError::Workspace {
                path: project_root.as_ref().to_path_buf(),
                detail: error.to_string(),
            })?;
        let program = program.as_ref().to_os_string();
        let mut child = Command::new(&program)
            .arg("serve")
            .arg("--stdio")
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| ContextError::Spawn {
                program: program.to_string_lossy().into_owned(),
                detail: error.to_string(),
            })?;
        let stdin = child.stdin.take().ok_or_else(|| ContextError::Spawn {
            program: program.to_string_lossy().into_owned(),
            detail: "child stdin was not piped".into(),
        })?;
        let stdout = child.stdout.take().ok_or_else(|| ContextError::Spawn {
            program: program.to_string_lossy().into_owned(),
            detail: "child stdout was not piped".into(),
        })?;
        let client = Client::new(BufReader::new(stdout), BufWriter::new(stdin));
        match Self::build(manifest, &root, Box::new(client)) {
            Ok(mut context) => {
                context.child = Some(child);
                Ok(context)
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                Err(error)
            }
        }
    }

    /// Connect to an in-process [`Handler`] instead of a wire transport.
    ///
    /// This is the test seam (`FakeNile`); the handler still sees the same
    /// typed `Call` and returns the same `Reply` the real server would.
    pub fn from_handler<H>(
        manifest: Manifest,
        project_root: impl AsRef<Path>,
        handler: H,
    ) -> Result<Self, ContextError>
    where
        H: Handler + 'static,
    {
        Self::build(
            manifest,
            project_root,
            Box::new(HandlerTransport { handler }),
        )
    }

    /// The manifest this session started with.
    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    /// The provenance actor nile records: `Agent("<name>/<version>")`.
    pub fn actor(&self) -> &Actor {
        &self.actor
    }

    /// The canonical project root.
    pub fn project_root(&self) -> &Path {
        &self.project_root
    }

    /// The canonical expert workspace under `experts/<name>/`.
    pub fn workspace(&self) -> &Path {
        &self.workspace
    }

    /// The last known project revision.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// The artifact store rooted at the workspace.
    pub fn artifacts(&self) -> &ArtifactStore {
        &self.artifacts
    }

    /// The case registry under `<workspace>/cases`.
    pub fn cases(&self) -> &CaseStore {
        &self.cases
    }

    /// Re-read `hello`, refuse a capability mismatch, and update the
    /// revision. Call this after a conflict or before applying a fresh
    /// proposal.
    pub fn refresh(&mut self) -> Result<Hello, ContextError> {
        let hello = read_hello(&mut *self.transport)?;
        self.manifest.check(&hello)?;
        self.revision = hello.revision;
        self.hello = hello.clone();
        Ok(hello)
    }

    /// Alias for [`ExpertContext::refresh`].
    pub fn hello(&mut self) -> Result<Hello, ContextError> {
        self.refresh()
    }

    /// Start a draft for `sequence` at the current revision.
    pub fn draft(&self, sequence: u32, title: impl Into<String>) -> IntentDraft {
        IntentDraft::new(sequence, title, self.revision)
    }

    /// Store a proposal through `intent.propose`.
    ///
    /// The manifest is checked again first: a session that somehow connects
    /// to a server without the required methods still refuses to propose.
    pub fn propose(&mut self, draft: IntentDraft) -> Result<Intent, ContextError> {
        self.manifest.check(&self.hello)?;
        let call = draft.into_call(&self.manifest);
        match self.transport.call(call)? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// List stored intents, optionally filtered to one target sequence.
    pub fn intents(&mut self, sequence: Option<u32>) -> Result<IntentListReply, ContextError> {
        match self.transport.call(Call::IntentList { sequence })? {
            Reply::Intents(list) => Ok(list),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Read one intent by id.
    pub fn intent(&mut self, id: u64) -> Result<Intent, ContextError> {
        match self.transport.call(Call::IntentGet { id })? {
            Reply::Intent(intent) => Ok(intent),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Read the whole project (`project.show`).
    ///
    /// This is the read side of the connection: planning needs the timeline,
    /// pool and annotations, while mutations still go through typed methods.
    pub fn show(&mut self) -> Result<Project, ContextError> {
        match self.transport.call(Call::ProjectShow)? {
            Reply::Project(project) => Ok(project),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// List the project's sequences and the active id (`sequence.list`).
    pub fn sequences(&mut self) -> Result<SequenceList, ContextError> {
        match self.transport.call(Call::SequenceList)? {
            Reply::Sequences(list) => Ok(list),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Make `id` the active sequence (`sequence.use`); session state, no
    /// model write. Batch runs switch back to their source before each plan.
    pub fn use_sequence(&mut self, id: u32) -> Result<(), ContextError> {
        match self.transport.call(Call::SequenceUse { id })? {
            Reply::Sequence(_) => Ok(()),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Summarize the shared media pool (`media.list`).
    pub fn media(&mut self) -> Result<MediaList, ContextError> {
        match self.transport.call(Call::MediaList)? {
            Reply::Media(list) => Ok(list),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Store a transcript for `asset` (`analysis.add`) and return its
    /// content address. Analysis state, not a project write.
    pub fn add_transcript(&mut self, asset: u32, words: Vec<Word>) -> Result<String, ContextError> {
        match self.transport.call(Call::AnalysisAdd { asset, words })? {
            Reply::Analysis(hash) => Ok(hash.hash),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// List stored transcripts and/or analyzer products (`analysis.list`).
    pub fn analysis(
        &mut self,
        kind: Option<AnalysisKind>,
    ) -> Result<AnalysisListReply, ContextError> {
        match self.transport.call(Call::AnalysisList { kind })? {
            Reply::AnalysisList(list) => Ok(list),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Read one stored transcript or product by content address.
    pub fn analysis_record(
        &mut self,
        hash: impl Into<String>,
    ) -> Result<AnalysisRecord, ContextError> {
        match self
            .transport
            .call(Call::AnalysisGet { hash: hash.into() })?
        {
            Reply::AnalysisRecord(record) => Ok(record),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Load every stored transcript (`analysis.list` + `analysis.get`).
    pub fn transcripts(&mut self) -> Result<Vec<Transcript>, ContextError> {
        let list = self.analysis(Some(AnalysisKind::Transcript))?;
        let mut transcripts = Vec::new();
        for item in list.items {
            let hash = match item {
                nle_protocol::AnalysisSummary::Transcript { hash, .. } => hash,
                nle_protocol::AnalysisSummary::Product { .. } => continue,
            };
            if let AnalysisRecord::Transcript { transcript, .. } = self.analysis_record(hash)? {
                transcripts.push(transcript);
            }
        }
        Ok(transcripts)
    }

    /// Undo the active sequence's last recorded change (`undo`), updating the
    /// tracked revision from the reply.
    pub fn undo(&mut self) -> Result<Outcome, ContextError> {
        match self.transport.call(Call::Undo {
            base_revision: self.revision,
        })? {
            Reply::Outcome(outcome) => {
                self.revision = outcome.revision;
                self.hello.revision = self.revision;
                Ok(outcome)
            }
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Simulate an intent against the live project (`intent.preview`).
    pub fn preview_intent(&mut self, id: u64) -> Result<Preview, ContextError> {
        match self.transport.call(Call::IntentPreview { id })? {
            Reply::Preview(preview) => Ok(preview),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Request a bounded contact sheet from nile at exact times and/or cut points.
    pub fn look_sheet(
        &mut self,
        sequence: Option<u32>,
        times: Vec<Seconds>,
        cuts: bool,
    ) -> Result<LookSheetReply, ContextError> {
        match self.transport.call(Call::LookSheet {
            sequence,
            times,
            cuts,
            columns: None,
            width: None,
            height: None,
        })? {
            Reply::LookSheet(reply) => Ok(reply),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Read a bounded transcript/silence slice for one asset window.
    pub fn listen_transcript(
        &mut self,
        asset: u32,
        transcript: Option<String>,
        start: Option<Seconds>,
        duration: Option<Seconds>,
    ) -> Result<TranscriptSlice, ContextError> {
        match self.transport.call(Call::ListenTranscript {
            asset,
            transcript,
            start,
            duration,
            silence_min: None,
            max_words: None,
        })? {
            Reply::Transcript(slice) => Ok(slice),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Read a bounded loudness/silence slice from a stored audio product.
    pub fn listen_levels(
        &mut self,
        product: impl Into<String>,
        start: Option<Seconds>,
        duration: Option<Seconds>,
    ) -> Result<AudioLevelSlice, ContextError> {
        match self.transport.call(Call::ListenLevels {
            product: product.into(),
            start,
            duration,
            max_windows: None,
        })? {
            Reply::Levels(slice) => Ok(slice),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// List the named expectation catalog.
    pub fn expectation_catalog(&mut self) -> Result<ExpectationCatalogReply, ContextError> {
        match self.transport.call(Call::ExpectationCatalog)? {
            Reply::Catalog(reply) => Ok(reply),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Evaluate one standalone catalog expectation deterministically.
    pub fn expectation_check(
        &mut self,
        check: CatalogCheck,
        sequence: Option<u32>,
    ) -> Result<CatalogVerdict, ContextError> {
        match self
            .transport
            .call(Call::ExpectationCheck { check, sequence })?
        {
            Reply::ExpectationCheck(verdict) => Ok(verdict),
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    /// Apply a proposed intent at the current revision.
    ///
    /// The server CAS-checks the request and the proposal's own base revision;
    /// a conflict is typed. Refresh and rebuild the proposal rather than
    /// retrying with a guessed token. Expert runs apply directly; callers that
    /// want a review stop before calling this (`--propose-only`).
    pub fn apply_intent(&mut self, id: u64) -> Result<IntentApplied, ContextError> {
        match self.transport.call(Call::IntentApply {
            id,
            base_revision: self.revision,
        })? {
            Reply::IntentApply(applied) => {
                self.revision = applied.outcome.revision;
                self.hello.revision = self.revision;
                Ok(*applied)
            }
            other => Err(ContextError::UnexpectedReply(other.kind())),
        }
    }

    fn build(
        manifest: Manifest,
        project_root: impl AsRef<Path>,
        transport: Box<dyn Transport>,
    ) -> Result<Self, ContextError> {
        manifest.validate()?;
        let requested = project_root.as_ref();
        let project_root =
            fs::canonicalize(requested).map_err(|error| ContextError::Workspace {
                path: requested.to_path_buf(),
                detail: error.to_string(),
            })?;
        let mut transport = transport;
        let hello = read_hello(&mut *transport)?;
        manifest.check(&hello)?;
        let workspace =
            crate::store::workspace_inside(&project_root, &manifest.state_dir(&project_root))
                .map_err(|error| ContextError::Workspace {
                    path: manifest.state_dir(&project_root),
                    detail: error.to_string(),
                })?;
        let artifacts = ArtifactStore::open(&workspace)?;
        let cases = CaseStore::open(&workspace)?;
        let actor = Actor::Agent(format!("{}/{}", manifest.name, manifest.version));
        Ok(Self {
            manifest,
            actor,
            project_root,
            workspace,
            revision: hello.revision,
            hello,
            transport,
            artifacts,
            cases,
            child: None,
        })
    }
}

impl Drop for ExpertContext {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl std::fmt::Debug for ExpertContext {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ExpertContext")
            .field("manifest", &self.manifest.name)
            .field("version", &self.manifest.version)
            .field("project_root", &self.project_root)
            .field("workspace", &self.workspace)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

fn read_hello(transport: &mut dyn Transport) -> Result<Hello, ContextError> {
    match transport.call(Call::Hello)? {
        Reply::Hello(hello) => Ok(hello),
        other => Err(ContextError::UnexpectedReply(other.kind())),
    }
}

trait Transport {
    fn call(&mut self, call: Call) -> Result<Reply, ClientError>;
}

impl<R: BufRead, W: Write> Transport for Client<R, W> {
    fn call(&mut self, call: Call) -> Result<Reply, ClientError> {
        Client::call(self, call)
    }
}

struct HandlerTransport<H> {
    handler: H,
}

impl<H: Handler> Transport for HandlerTransport<H> {
    fn call(&mut self, call: Call) -> Result<Reply, ClientError> {
        self.handler.handle(&call).map_err(ClientError::Server)
    }
}
