//! A durable run record for one expert invocation.
//!
//! A run is the post-review unit: the caller supplies a prompt, the expert
//! applies zero or more intents as derived sequences, and the workspace keeps
//! `runs/<id>.json` tying the prompt to the applied intents/sequences and the
//! revision range. `--propose-only` is recorded as `proposed`.

use std::fs::OpenOptions;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use nle_core::{EvidenceBundle, IntentState};
use nle_protocol::{ClientError, IntentApplied, REVISION_CONFLICT, RpcError};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::ArtifactStore;
use crate::context::{ContextError, ExpertContext};
use crate::intent::IntentDraft;
use crate::store::StoreError;

/// Schema tag for a workspace run record.
pub const RUN_SCHEMA: &str = "nile.expert-run/1";

/// Lifecycle of one expert run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// The run process is still working.
    Running,
    /// The run applied its outputs to the project.
    Applied,
    /// The caller stopped after proposing (`--propose-only`).
    Proposed,
    /// The run failed before finishing.
    Failed,
}

/// One sequence/intent produced by a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunOutput {
    /// Human label (`clip_01`, `9x16`, …).
    pub label: String,
    /// Applied (or proposed) intent id.
    pub intent: u64,
    /// Derived sequence id, when the intent created/selected one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Intent state at the end of the run.
    #[serde(default = "workspace_state")]
    pub state: IntentState,
    /// Opaque expert detail (aspect, candidate, frames, …).
    #[serde(default)]
    pub data: Value,
}

/// One reviewed intent's evidence in a run record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunEvidence {
    /// Stored intent id whose preview was reviewed.
    pub intent: u64,
    /// Evidence bundle returned by `intent.preview`.
    pub preview: EvidenceBundle,
}

/// The workspace record for one expert invocation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    /// Schema, [`RUN_SCHEMA`].
    pub schema: String,
    /// Store id, never recycled.
    pub id: u64,
    /// Expert name.
    pub expert: String,
    /// Expert version.
    pub expert_version: String,
    /// The caller's instructions.
    pub prompt: String,
    /// Source sequence when one was named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_sequence: Option<u32>,
    /// Run lifecycle state.
    pub status: RunStatus,
    /// Start time, unix milliseconds.
    pub started: u64,
    /// Last update time, unix milliseconds.
    pub updated: u64,
    /// Revision the run started from.
    pub base_revision: u64,
    /// Revision the run ended at.
    pub final_revision: u64,
    /// Produced intents/sequences in order.
    #[serde(default)]
    pub outputs: Vec<RunOutput>,
    /// Reviewed evidence bundles, one per applied or proposed intent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<RunEvidence>,
}

/// A restricted mutable view of a run record that cannot change its ledger
/// identity (`schema`, `id`, `expert`, `expert_version`, revisions).
pub struct RunDetailsMut<'a> {
    record: &'a mut RunRecord,
}

impl RunDetailsMut<'_> {
    /// The caller's instructions.
    pub fn prompt_mut(&mut self) -> &mut String {
        &mut self.record.prompt
    }

    /// Source sequence when one was named.
    pub fn source_sequence_mut(&mut self) -> &mut Option<u32> {
        &mut self.record.source_sequence
    }

    /// Produced intents/sequences in order.
    pub fn outputs_mut(&mut self) -> &mut Vec<RunOutput> {
        &mut self.record.outputs
    }

    /// Reviewed evidence bundles.
    pub fn evidence_mut(&mut self) -> &mut Vec<RunEvidence> {
        &mut self.record.evidence
    }
}

/// An open run record rooted in the expert workspace.
#[derive(Debug, Clone)]
pub struct Run {
    id: u64,
    record: RunRecord,
    artifacts: ArtifactStore,
}

fn workspace_state() -> IntentState {
    IntentState::Proposed
}

impl Run {
    /// The run id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Read the record.
    pub fn record(&self) -> &RunRecord {
        &self.record
    }

    /// Mutable access to expert-specific details (prompt, source sequence,
    /// outputs, evidence); ledger identity stays fixed in [`Run::id`] and the
    /// record fields `finish` writes.
    pub fn record_mut(&mut self) -> RunDetailsMut<'_> {
        let record = &mut self.record;
        record.updated = now_ms();
        RunDetailsMut { record }
    }

    /// The workspace-relative path (`runs/<id>.json`).
    pub fn path(&self) -> String {
        format!("runs/{}.json", self.id)
    }

    /// Append one output to the record.
    pub fn add_output(&mut self, output: RunOutput) {
        self.record.outputs.push(output);
        self.record.updated = now_ms();
    }

    /// Record the evidence bundle reviewed for `intent`.
    pub fn record_evidence(&mut self, intent: u64, preview: EvidenceBundle) {
        self.record.evidence.push(RunEvidence { intent, preview });
        self.record.updated = now_ms();
    }

    /// Persist the record with its final status/revision.
    pub fn finish(&mut self, status: RunStatus, final_revision: u64) -> Result<(), StoreError> {
        self.record.schema = RUN_SCHEMA.into();
        self.record.id = self.id;
        self.record.status = status;
        self.record.final_revision = final_revision;
        self.record.updated = now_ms();
        let bytes = serde_json::to_vec_pretty(&self.record).map_err(|error| StoreError::Json {
            path: PathBuf::from(self.path()),
            detail: error.to_string(),
        })?;
        let mut bytes = bytes;
        bytes.push(b'\n');
        self.artifacts.put("run", self.path(), &bytes)?;
        Ok(())
    }
}

/// Start a run record under the expert workspace.
pub fn begin_run(
    context: &ExpertContext,
    prompt: impl Into<String>,
    source_sequence: Option<u32>,
) -> Result<Run, StoreError> {
    let workspace = context.workspace();
    let artifacts = ArtifactStore::open(workspace)?;
    crate::store::ensure_dir_inside(workspace, &workspace.join("runs"))?;
    let lock_path = crate::store::safe_target(workspace, Path::new("runs/.lock"), true)?;
    let lock_file = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(&lock_path)
        .map_err(|error| StoreError::Io {
            path: lock_path.clone(),
            detail: error.to_string(),
        })?;
    lock_file.lock().map_err(|error| StoreError::Io {
        path: lock_path,
        detail: error.to_string(),
    })?;
    let id = next_id(workspace)?;
    let now = now_ms();
    let record = RunRecord {
        schema: RUN_SCHEMA.into(),
        id,
        expert: context.manifest().name.clone(),
        expert_version: context.manifest().version.clone(),
        prompt: prompt.into(),
        source_sequence,
        status: RunStatus::Running,
        started: now,
        updated: now,
        base_revision: context.revision(),
        final_revision: context.revision(),
        outputs: Vec::new(),
        evidence: Vec::new(),
    };
    let mut run = Run {
        id,
        record,
        artifacts,
    };
    run.finish(RunStatus::Running, context.revision())?;
    Ok(run)
}

/// Apply one intent from `build`, rebuilding it on a typed revision conflict.
///
/// `build` receives the refreshed context so plans are compiled against the
/// live project revision. One process can apply a whole batch this way without
/// human approval or a stale-CAS handoff.
pub fn apply_built<F>(
    context: &mut ExpertContext,
    mut build: F,
) -> Result<IntentApplied, ContextError>
where
    F: FnMut(&mut ExpertContext) -> Result<IntentDraft, ContextError>,
{
    let mut last = None;
    for _ in 0..4 {
        context.refresh()?;
        let draft = build(context)?;
        let intent = context.propose(draft)?;
        match context.apply_intent(intent.id) {
            Ok(applied) => return Ok(applied),
            Err(error) if is_conflict(&error) => {
                last = Some(error);
                continue;
            }
            Err(error) => return Err(error),
        }
    }
    Err(last.unwrap_or_else(|| {
        ContextError::Client(ClientError::Server(RpcError::invalid_params(
            "revision conflict retry exhausted",
        )))
    }))
}

fn is_conflict(error: &ContextError) -> bool {
    matches!(
        error,
        ContextError::Client(ClientError::Server(RpcError { code, .. })) if *code == REVISION_CONFLICT
    )
}

fn next_id(workspace: &Path) -> Result<u64, StoreError> {
    let dir = workspace.join("runs");
    let entries = match std::fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(StoreError::Invalid(format!(
                "run directory {} was not created",
                dir.display()
            )));
        }
        Err(error) => {
            return Err(StoreError::Io {
                path: dir,
                detail: error.to_string(),
            });
        }
    };
    let mut highest = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name();
        if let Some(id) = name
            .to_str()
            .and_then(|name| name.strip_suffix(".json"))
            .and_then(|stem| stem.parse::<u64>().ok())
        {
            highest = highest.max(id);
        }
    }
    let floor = highest
        .checked_add(1)
        .ok_or_else(|| StoreError::Invalid("run id space exhausted".into()))?;
    let high_water = dir.join(".next-id");
    let current = match std::fs::read_to_string(&high_water) {
        Ok(text) => text.trim().parse::<u64>().map_err(|error| {
            StoreError::Invalid(format!(
                "run id counter {} is invalid: {error}",
                high_water.display()
            ))
        })?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => floor,
        Err(error) => {
            return Err(StoreError::Io {
                path: high_water,
                detail: error.to_string(),
            });
        }
    }
    .max(floor);
    let next = current
        .checked_add(1)
        .ok_or_else(|| StoreError::Invalid("run id space exhausted".into()))?;
    crate::store::atomic_write(
        workspace,
        Path::new("runs/.next-id"),
        next.to_string().as_bytes(),
    )?;
    Ok(current)
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}
