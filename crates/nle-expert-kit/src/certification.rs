//! Fixture acceptance reports for experts.
//!
//! A certification report records one expert run end to end: what it
//! inspected, proposed with expectations, reviewed as an evidence bundle,
//! applied, and recorded. The schema and persistence live in the kit so an
//! expert or a fixture harness can certify a run without putting expert
//! lifecycle code into nile.

use nle_core::EvidenceBundle;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::artifact::ArtifactStore;
use crate::run::{RUN_SCHEMA, RunRecord, RunStatus};
use crate::store::StoreError;

/// Schema tag for a stored certification report.
pub const CERTIFICATION_SCHEMA: &str = "nile.expert-certification/1";

/// Why a certification report could not be validated, read or written.
#[derive(Debug, Error)]
pub enum CertificationError {
    /// The report violates the certification contract.
    #[error("invalid certification report: {0}")]
    Invalid(String),
    /// A stored report did not parse as JSON.
    #[error("certification JSON: {0}")]
    Json(#[from] serde_json::Error),
    /// The expert workspace store refused the read or write.
    #[error(transparent)]
    Store(#[from] StoreError),
}

/// One recorded stage of the certified flow.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificationStep {
    /// Stage name (`inspect`, `propose`, `review`, `apply`, `record`).
    pub name: String,
    /// Whether the stage completed and passed its check.
    pub ok: bool,
    /// Human-readable explanation or summary for the stage.
    pub detail: String,
}

/// Why a certification did not pass.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CertificationFailure {
    /// Stage that failed.
    pub step: String,
    /// The refusal or failed check, in human-facing wording.
    pub message: String,
}

/// One expert run's certification report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CertificationReport {
    /// Schema, [`CERTIFICATION_SCHEMA`].
    pub schema: String,
    /// Expert name.
    pub expert: String,
    /// Expert version.
    pub expert_version: String,
    /// Prompt or fixture acceptance label.
    pub prompt: String,
    /// Whether every stage passed.
    pub certified: bool,
    /// Project revision the run started from.
    pub base_revision: u64,
    /// Project revision when the certification finished.
    pub final_revision: u64,
    /// Ordered stages and their outcomes.
    pub steps: Vec<CertificationStep>,
    /// Evidence bundles reviewed before each apply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<EvidenceBundle>,
    /// Workspace-relative path of the run ledger record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_path: Option<String>,
    /// Persisted run record for the same invocation.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run: Option<RunRecord>,
    /// Explicit failure stage and reason when `certified` is false.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub failure: Option<CertificationFailure>,
}

impl CertificationReport {
    /// Start an unsealed report for `expert`/`expert_version`.
    pub fn new(
        expert: impl Into<String>,
        expert_version: impl Into<String>,
        prompt: impl Into<String>,
        base_revision: u64,
    ) -> Self {
        Self {
            schema: CERTIFICATION_SCHEMA.into(),
            expert: expert.into(),
            expert_version: expert_version.into(),
            prompt: prompt.into(),
            certified: false,
            base_revision,
            final_revision: base_revision,
            steps: Vec::new(),
            evidence: Vec::new(),
            run_path: None,
            run: None,
            failure: None,
        }
    }

    /// Record one passed stage.
    pub fn pass(&mut self, name: impl Into<String>, detail: impl Into<String>) {
        self.steps.push(CertificationStep {
            name: name.into(),
            ok: true,
            detail: detail.into(),
        });
        self.certified = false;
    }

    /// Record the failing stage and reason; later stages are not run.
    pub fn fail(&mut self, name: impl Into<String>, message: impl Into<String>) {
        let name = name.into();
        let message = message.into();
        self.steps.push(CertificationStep {
            name: name.clone(),
            ok: false,
            detail: message.clone(),
        });
        self.failure = Some(CertificationFailure {
            step: name,
            message,
        });
        self.certified = false;
    }

    /// Compute and return whether every recorded stage passed.
    pub fn seal(&mut self) -> bool {
        self.certified = self.failure.is_none()
            && !self.steps.is_empty()
            && self.steps.iter().all(|step| step.ok);
        self.certified
    }

    /// Check the report before it is printed or persisted.
    pub fn validate(&self) -> Result<(), CertificationError> {
        if self.schema != CERTIFICATION_SCHEMA {
            return Err(CertificationError::Invalid(format!(
                "schema {:?} is not {CERTIFICATION_SCHEMA:?}",
                self.schema
            )));
        }
        if self.expert.trim().is_empty() || self.expert_version.trim().is_empty() {
            return Err(CertificationError::Invalid(
                "expert name and version must be non-empty".into(),
            ));
        }
        if self.prompt.trim().is_empty() {
            return Err(CertificationError::Invalid(
                "prompt must be non-empty".into(),
            ));
        }
        if self.final_revision < self.base_revision {
            return Err(CertificationError::Invalid(
                "final revision precedes base revision".into(),
            ));
        }
        if self.steps.is_empty() {
            return Err(CertificationError::Invalid("report has no stages".into()));
        }
        self.validate_stages()?;
        self.validate_outcome()?;
        self.validate_run()
    }

    fn validate_stages(&self) -> Result<(), CertificationError> {
        const START: u8 = 0;
        const INSPECTED: u8 = 1;
        const PROPOSED: u8 = 2;
        const REVIEWED: u8 = 3;
        const APPLIED: u8 = 4;
        const RECORDED: u8 = 5;
        let mut state = START;
        for (index, step) in self.steps.iter().enumerate() {
            if step.name.trim().is_empty() || step.detail.trim().is_empty() {
                return Err(CertificationError::Invalid(
                    "stage name and detail must be non-empty".into(),
                ));
            }
            if index + 1 < self.steps.len() && !step.ok {
                return Err(CertificationError::Invalid(
                    "a failed stage must be the final stage".into(),
                ));
            }
            let next = match (state, step.name.as_str()) {
                (START, "inspect") => INSPECTED,
                (INSPECTED | APPLIED, "propose") => PROPOSED,
                (PROPOSED, "review") => REVIEWED,
                (REVIEWED, "apply") => APPLIED,
                (APPLIED, "record") => RECORDED,
                _ => {
                    return Err(CertificationError::Invalid(format!(
                        "stage {:?} is unknown or out of order",
                        step.name
                    )));
                }
            };
            if next == RECORDED && index + 1 != self.steps.len() {
                return Err(CertificationError::Invalid(
                    "record must be the final stage".into(),
                ));
            }
            state = next;
        }
        if self.failure.is_none() && state != RECORDED {
            return Err(CertificationError::Invalid(
                "certified report must end with record".into(),
            ));
        }
        Ok(())
    }

    fn validate_outcome(&self) -> Result<(), CertificationError> {
        let all_ok = self.steps.iter().all(|step| step.ok);
        match (&self.failure, self.certified) {
            (None, true) => {
                if !all_ok {
                    return Err(CertificationError::Invalid(
                        "certified report has a failed stage".into(),
                    ));
                }
                if self.evidence.is_empty() {
                    return Err(CertificationError::Invalid(
                        "certified report has no reviewed evidence".into(),
                    ));
                }
            }
            (Some(failure), false) => {
                if failure.step.trim().is_empty() || failure.message.trim().is_empty() {
                    return Err(CertificationError::Invalid(
                        "failure step and message must be non-empty".into(),
                    ));
                }
                let last = self.steps.last().ok_or_else(|| {
                    CertificationError::Invalid("failure report has no stages".into())
                })?;
                if last.ok || last.name != failure.step || last.detail != failure.message {
                    return Err(CertificationError::Invalid(format!(
                        "failure step {:?} is not the final failed stage",
                        failure.step
                    )));
                }
            }
            (None, false) => {
                return Err(CertificationError::Invalid(
                    "uncertified report has no failure".into(),
                ));
            }
            (Some(_), true) => {
                return Err(CertificationError::Invalid(
                    "certified report carries a failure".into(),
                ));
            }
        }
        Ok(())
    }

    fn validate_run(&self) -> Result<(), CertificationError> {
        let (path, run) = match (&self.run_path, &self.run) {
            (Some(path), Some(run)) => (path, run),
            _ => {
                return Err(CertificationError::Invalid(
                    "report must record run_path and run together".into(),
                ));
            }
        };
        if run.schema != RUN_SCHEMA {
            return Err(CertificationError::Invalid(format!(
                "run record schema {:?} is not {RUN_SCHEMA:?}",
                run.schema
            )));
        }
        if run.expert != self.expert
            || run.expert_version != self.expert_version
            || run.prompt != self.prompt
        {
            return Err(CertificationError::Invalid(
                "run record identity or prompt does not match the report".into(),
            ));
        }
        if run.base_revision != self.base_revision || run.final_revision != self.final_revision {
            return Err(CertificationError::Invalid(
                "run record revisions do not match the report".into(),
            ));
        }
        let expected_path = format!("runs/{}.json", run.id);
        if path != &expected_path {
            return Err(CertificationError::Invalid(format!(
                "run_path {path:?} does not name run #{}",
                run.id
            )));
        }
        let expected_status = if self.certified {
            RunStatus::Applied
        } else {
            RunStatus::Failed
        };
        if run.status != expected_status {
            return Err(CertificationError::Invalid(format!(
                "run record status {:?} does not match the report",
                run.status
            )));
        }
        if self.certified && run.outputs.is_empty() {
            return Err(CertificationError::Invalid(
                "certified run record has no outputs".into(),
            ));
        }
        let evidence_matches = run.evidence.len() == self.evidence.len()
            && run
                .evidence
                .iter()
                .zip(&self.evidence)
                .all(|(recorded, reviewed)| {
                    recorded.intent == recorded.preview.provenance.intent
                        && &recorded.preview == reviewed
                });
        if !evidence_matches {
            return Err(CertificationError::Invalid(
                "run record evidence does not match the report".into(),
            ));
        }
        Ok(())
    }
}

/// Workspace-relative certification path for `run_id`.
pub fn certification_path(run_id: u64) -> String {
    format!("certifications/{run_id}.json")
}

fn ensure_run_id(report: &CertificationReport, run_id: u64) -> Result<(), CertificationError> {
    let recorded = report.run.as_ref().map(|run| run.id);
    if recorded != Some(run_id) {
        return Err(CertificationError::Invalid(format!(
            "certification run id {run_id} does not match report run {recorded:?}"
        )));
    }
    Ok(())
}

/// Validate and atomically write a report under the expert workspace.
pub fn save_certification(
    artifacts: &ArtifactStore,
    run_id: u64,
    report: &CertificationReport,
) -> Result<nle_core::ArtifactRef, CertificationError> {
    report.validate()?;
    ensure_run_id(report, run_id)?;
    let mut bytes = serde_json::to_vec_pretty(report)?;
    bytes.push(b'\n');
    let path = certification_path(run_id);
    Ok(artifacts.put("certification", path, &bytes)?)
}

/// Read and validate a certification report from the expert workspace.
pub fn load_certification(
    artifacts: &ArtifactStore,
    run_id: u64,
) -> Result<CertificationReport, CertificationError> {
    let path = certification_path(run_id);
    let bytes = artifacts.read(&path)?;
    let report: CertificationReport = serde_json::from_slice(&bytes)?;
    report.validate()?;
    ensure_run_id(&report, run_id)?;
    Ok(report)
}
