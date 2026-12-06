//! Apply an approved intent, render it, check it and keep the report.
//!
//! The expert never approves. It applies an intent the human gate already
//! moved to `approved` (or a policy skipped), submits a durable export of the
//! resulting sequence, waits for the terminal record, runs
//! `annotation.check` against the retained render report, and writes the
//! result under its own workspace.

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use nle_core::jobs::{ExportPreset, JobExport, JobRecord, JobState};
use nle_core::{ArtifactRef, CheckReport, RenderReport};
use nle_expert_kit::ExpertContext;
use nle_protocol::IntentApplied;
use serde::{Deserialize, Serialize};

use crate::candidate::{Candidate, CandidateSource};
use crate::error::Error;
use crate::plan::{ClipPlan, PLAN_SCHEMA, PlannedAudio, preflight_sequence};

/// The report artifact's schema.
pub const REPORT_SCHEMA: &str = "clip.report/4";

/// One completed delivery, from applied intent to retained report.
#[derive(Debug, Clone)]
pub struct Delivery {
    /// The applied intent and its edit outcome.
    pub applied: IntentApplied,
    /// The sequence that was rendered (the intent's new active sequence).
    pub sequence: u32,
    /// The durable render record.
    pub job: JobRecord,
    /// The expectation verdicts for the render.
    pub checks: CheckReport,
    /// The workspace-relative report artifact.
    pub artifact: ArtifactRef,
    /// The absolute deliverable path inside the workspace.
    pub output: PathBuf,
    /// The serialized report that was written.
    pub report: DeliveryReport,
}

/// The JSON report written to `reports/intent-<id>.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeliveryReport {
    /// Report schema, [`REPORT_SCHEMA`].
    pub schema: String,
    /// Expert name (`clip`).
    pub expert: String,
    /// Expert version.
    pub expert_version: String,
    /// The applied intent id.
    pub intent: u64,
    /// The rendered sequence id.
    pub sequence: u32,
    /// The revision the intent was proposed against.
    pub base_revision: u64,
    /// The candidate carried in the intent payload, when it parses.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidate: Option<Candidate>,
    /// The audio segment composed under the clip, when the plan recorded one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<PlannedAudio>,
    /// How the candidate was chosen.
    pub selection: String,
    /// The durable render record (snapshot revision, report path, output).
    pub job: JobRecord,
    /// The expectation checks that ran against the render report.
    pub checks: CheckReport,
    /// The absolute deliverable path.
    pub output: String,
    /// Creation time, unix milliseconds.
    pub created: u64,
}

/// Apply an already-approved intent. The kit/server enforces the gate.
pub fn apply_approved(context: &mut ExpertContext, intent_id: u64) -> Result<IntentApplied, Error> {
    Ok(context.apply_intent(intent_id)?)
}

/// Apply an approved intent, export its sequence, check the report, and write
/// `reports/intent-<id>.json` through the artifact store.
///
/// `output` is relative to the expert workspace (or absolute inside it); an
/// escaping path is refused before nile is asked to render.
pub fn deliver(
    context: &mut ExpertContext,
    intent_id: u64,
    output: Option<PathBuf>,
    timeout: Duration,
) -> Result<Delivery, Error> {
    // Refuse an escaping output before the intent touches the project: a bad
    // path must not leave an applied edit behind.
    let workspace = context.workspace().to_path_buf();
    let path =
        output.unwrap_or_else(|| PathBuf::from(format!("deliverables/intent-{intent_id}.mp4")));
    let output = confine(&workspace, path)?;
    // Preflight the destination before the intent applies: a render that
    // would replace an existing (or dangling) deliverable must not leave an
    // applied edit behind.
    if std::fs::symlink_metadata(&output).is_ok() {
        return Err(Error::OutputExists(output));
    }

    // An intent's export needs its source sequence's rate: a derive inherits
    // `fps` from `Derive.from`, and a no-plan intent edits `sequence` in
    // place. Neither is necessarily the active sequence. Without a rate the
    // apply would land and the export would fail with "add a clip first";
    // refuse before the intent touches the project. A derive with an explicit
    // fps override does not need the source rate.
    let intent = context.intent(intent_id)?;
    let project = context.show()?;
    match &intent.sequence_plan {
        Some(nle_core::IntentSequence::Derive {
            from: _,
            fps: Some(_),
            ..
        }) => {}
        Some(nle_core::IntentSequence::Derive { from, .. }) => {
            preflight_sequence(&project, *from)?;
        }
        _ => preflight_sequence(&project, intent.sequence)?,
    }

    let applied = apply_approved(context, intent_id)?;
    let sequences = context.sequences()?;
    let sequence = sequences.active;
    let job = context.submit_job(
        output.clone(),
        sequence,
        JobExport {
            preset: ExportPreset::Preview,
            ..JobExport::default()
        },
    )?;
    let job = wait_for_job(context, job.id, timeout)?;
    if job.state != JobState::Done {
        return Err(Error::JobFailed {
            id: job.id,
            state: job.state,
            detail: job
                .error
                .as_deref()
                .map(|error| format!(": {error}"))
                .unwrap_or_default(),
        });
    }
    let render_report = job
        .report
        .clone()
        .unwrap_or_else(|| RenderReport::sidecar_path(&job.output));
    let checks = context.annotation_check(render_report, Some(sequence), Vec::new())?;
    let plan = plan_from_payload(&applied.intent.payload)?;
    let candidate = plan.as_ref().map(|plan| plan.candidate.clone());
    let audio = plan.and_then(|plan| plan.audio);
    let method = selection_label(candidate.as_ref());
    let report = DeliveryReport {
        schema: REPORT_SCHEMA.into(),
        expert: crate::EXPERT_NAME.into(),
        expert_version: crate::EXPERT_VERSION.into(),
        intent: applied.intent.id,
        sequence,
        base_revision: applied.intent.base_revision,
        candidate,
        audio,
        selection: method.into(),
        job: job.clone(),
        checks: checks.clone(),
        output: job.output.to_string_lossy().into_owned(),
        created: now_ms(),
    };
    let mut bytes = serde_json::to_vec_pretty(&report)
        .map_err(|error| Error::Invalid(format!("serializing the delivery report: {error}")))?;
    bytes.push(b'\n');
    let artifact = context
        .artifacts()
        .put("report", report_path(intent_id), &bytes)?;
    Ok(Delivery {
        applied,
        sequence,
        job,
        checks,
        artifact,
        output,
        report,
    })
}

/// Read a clip plan from an intent payload, refusing a stale schema.
///
/// A payload without a `schema` key is not a clip plan (another expert's
/// intent); a payload that names one must parse and be current. Silently
/// dropping it would write a report with no candidate or audio.
fn plan_from_payload(payload: &serde_json::Value) -> Result<Option<ClipPlan>, Error> {
    let Some(schema) = payload.get("schema") else {
        return Ok(None);
    };
    // Name a stale version before deserializing: it can miss a new required
    // field, and a missing-field error hides the real problem.
    if schema.as_str() != Some(PLAN_SCHEMA) {
        return Err(Error::Invalid(format!(
            "intent payload is {} not {}",
            schema.as_str().unwrap_or("an unknown schema"),
            PLAN_SCHEMA
        )));
    }
    let plan: ClipPlan = serde_json::from_value(payload.clone())
        .map_err(|error| Error::Invalid(format!("intent payload is not a clip plan: {error}")))?;
    Ok(Some(plan))
}

/// Poll `job.get` until the job reaches a terminal state or `timeout` expires.
pub fn wait_for_job(
    context: &mut ExpertContext,
    id: u64,
    timeout: Duration,
) -> Result<JobRecord, Error> {
    let started = Instant::now();
    loop {
        let job = context.job(id)?;
        if job.state.is_terminal() {
            return Ok(job);
        }
        if started.elapsed() >= timeout {
            return Err(Error::JobTimeout { id, timeout });
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The workspace-relative report path for an intent.
pub fn report_path(intent_id: u64) -> String {
    format!("reports/intent-{intent_id}.json")
}

fn confine(workspace: &Path, path: PathBuf) -> Result<PathBuf, Error> {
    let relative = if path.is_absolute() {
        path.strip_prefix(workspace)
            .map_err(|_| Error::OutsideWorkspace(path.clone()))?
            .to_path_buf()
    } else {
        path.clone()
    };
    let mut clean = PathBuf::new();
    for component in relative.components() {
        match component {
            Component::Normal(name) => clean.push(name),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(Error::OutsideWorkspace(path));
            }
        }
    }
    let Some(file_name) = clean.file_name().map(|name| name.to_os_string()) else {
        return Err(Error::OutsideWorkspace(path));
    };
    let target = workspace.join(&clean);
    let parent = target.parent().unwrap_or(workspace);
    let parent = ensure_parent_inside(workspace, parent, &target)?;
    Ok(parent.join(file_name))
}

/// Create the deliverable's parent directory, proving the nearest existing
/// ancestor is inside `workspace` first. A `create_dir_all` before that proof
/// would already have made the escaping directories.
fn ensure_parent_inside(workspace: &Path, parent: &Path, target: &Path) -> Result<PathBuf, Error> {
    match nle_expert_kit::ensure_dir_inside(workspace, parent) {
        Ok(directory) => Ok(directory),
        Err(nle_expert_kit::StoreError::Invalid(_)) => {
            Err(Error::OutsideWorkspace(target.to_path_buf()))
        }
        Err(nle_expert_kit::StoreError::Io { path, detail }) => Err(Error::Io { path, detail }),
        Err(error) => Err(Error::Store(error)),
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
}

/// Human-facing provenance for the report; `None` means the payload did not
/// parse (an old or malformed plan), not "deterministic".
fn selection_label(candidate: Option<&Candidate>) -> &'static str {
    match candidate.map(|candidate| candidate.source) {
        Some(CandidateSource::Selection) => "mined selection; model-assisted",
        Some(CandidateSource::Deterministic) => "deterministic transcript run; no model call",
        None => "unknown; intent plan did not parse",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unparseable_plan_is_labelled_unknown_not_deterministic() {
        assert_eq!(selection_label(None), "unknown; intent plan did not parse");
        assert_eq!(
            selection_label(Some(&Candidate {
                asset: 1,
                asset_name: "cam_a.mp4".into(),
                start: nle_core::Seconds::from_integer(0),
                end: nle_core::Seconds::from_integer(1),
                words: Vec::new(),
                score: 0,
                rationale: "r".into(),
                source: CandidateSource::Deterministic,
            })),
            "deterministic transcript run; no model call"
        );
    }

    #[test]
    fn output_paths_cannot_escape_the_workspace() {
        let dir = tempfile::tempdir().expect("temp dir");
        let workspace = std::fs::canonicalize(dir.path()).expect("canonical");
        assert_eq!(
            confine(&workspace, PathBuf::from("deliverables/out.mp4")).expect("inside"),
            workspace.join("deliverables/out.mp4")
        );
        for bad in ["../out.mp4", "deliverables/../../out.mp4", "/tmp/out.mp4"] {
            assert!(
                confine(&workspace, PathBuf::from(bad)).is_err(),
                "{bad} escaped"
            );
        }
    }

    #[test]
    fn a_symlinked_output_parent_is_refused_before_creating_directories() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let workspace = std::fs::canonicalize(dir.path()).expect("canonical workspace");
        let outside = tempfile::tempdir().expect("temp outside");
        let outside = std::fs::canonicalize(outside.path()).expect("canonical outside");
        std::os::unix::fs::symlink(&outside, workspace.join("escape")).expect("directory symlink");

        let error = confine(&workspace, PathBuf::from("escape/new/dir/out.mp4"))
            .expect_err("a symlinked parent must be refused");
        assert!(
            matches!(error, Error::OutsideWorkspace(_)),
            "unexpected error: {error:?}"
        );
        assert!(
            !outside.join("new").exists(),
            "confine created {} outside the workspace",
            outside.join("new").display()
        );
    }

    #[test]
    fn a_stale_plan_payload_is_refused_not_dropped() {
        let error = plan_from_payload(&serde_json::json!({"schema": "clip.plan/5"}))
            .expect_err("a stale plan");
        let text = error.to_string();
        assert!(
            text.contains("clip.plan/5") && text.contains(PLAN_SCHEMA),
            "{text}"
        );
    }

    #[test]
    fn a_payload_without_a_schema_is_not_a_clip_plan() {
        assert!(
            plan_from_payload(&serde_json::json!({"candidate": "fixture"}))
                .expect("not a plan")
                .is_none()
        );
    }
}
