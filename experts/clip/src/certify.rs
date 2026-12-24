//! Fixture acceptance: inspect, propose, review evidence, apply and record.
//!
//! `certify` drives the clip expert through the full verifiable loop and
//! persists both the normal run ledger record and a `certification` report
//! under the expert workspace. A refusal or failed check is captured in the
//! report with its stage and reason instead of disappearing into a bare CLI
//! error. Rendering remains nile's job.

use nle_core::expect::CheckResult;
use nle_core::{EvidenceBundle, Intent, IntentState};
use nle_expert_kit::{
    CertificationReport, ExpertContext, Run, RunRecord, RunStatus, begin_run, save_certification,
};

use crate::candidate::SelectOptions;
use crate::error::Error;
use crate::inspect::inspect;
use crate::run::{clip_count, proposal_for_clip, record_outputs, review_evidence};

/// Inputs for one certified clip run.
#[derive(Debug, Clone)]
pub struct CertifyOptions {
    /// Prompt or fixture acceptance label recorded in the run and report.
    pub prompt: String,
    /// Planner options (selection and preparation inputs).
    pub options: SelectOptions,
}

struct StepFailure {
    step: &'static str,
    error: Error,
}

fn step_failure(step: &'static str, error: impl Into<Error>) -> StepFailure {
    StepFailure {
        step,
        error: error.into(),
    }
}

/// Run the clip expert end to end and return its certification report.
///
/// Expected step failures (inspection, proposal/decode, review, apply or
/// record) return `Ok(report)` with `certified == false` and the failed stage
/// explained; the report and failed run record stay in the expert workspace.
/// Only infrastructure failures before the report/run can be created return
/// `Err`.
pub fn certify(
    context: &mut ExpertContext,
    options: &CertifyOptions,
) -> Result<CertificationReport, Error> {
    let project = context.show()?;
    let source_sequence = (!project.sequences.is_empty()).then(|| project.active_id());
    let mut run = begin_run(context, options.prompt.clone(), source_sequence)?;
    let mut report = CertificationReport::new(
        context.manifest().name.clone(),
        context.manifest().version.clone(),
        options.prompt.clone(),
        context.revision(),
    );
    if let Err(failure) = drive(context, options, &mut run, &mut report) {
        return failed_report(context, &mut run, report, failure);
    }
    if let Err(failure) = record_run(context, &mut run, &mut report) {
        return failed_report(context, &mut run, report, failure);
    }
    report.seal();
    save_certification(context.artifacts(), run.id(), &report)?;
    Ok(report)
}

fn drive(
    context: &mut ExpertContext,
    options: &CertifyOptions,
    run: &mut Run,
    report: &mut CertificationReport,
) -> Result<(), StepFailure> {
    let inspection = inspect(context).map_err(|error| step_failure("inspect", error))?;
    report.pass(
        "inspect",
        format!(
            "r{} · {} sequence(s) · {} media · {} transcript(s) · selection {}",
            inspection.revision,
            inspection.sequences,
            inspection.media,
            inspection.transcripts,
            if inspection.selection {
                "present"
            } else {
                "absent"
            }
        ),
    );
    let count =
        clip_count(context, &options.options).map_err(|error| step_failure("propose", error))?;
    if count == 0 {
        return Err(step_failure("propose", Error::NoSelectionCandidate));
    }
    for index in 0..count {
        if let Some(source) = inspection.active_sequence {
            context
                .use_sequence(source)
                .map_err(|error| step_failure("propose", error))?;
        }
        let mut opts = options.options.clone();
        opts.selection_index = index;
        let (plans, intent) =
            proposal_for_clip(context, &opts).map_err(|error| step_failure("propose", error))?;
        report.pass(
            "propose",
            format!(
                "intent #{} ({} expectation(s)) at r{}",
                intent.id,
                expectation_count(&intent),
                intent.base_revision
            ),
        );
        let evidence = review(context, &intent, report)?;
        report.evidence.push(evidence.clone());
        run.record_evidence(intent.id, evidence);
        let applied = context
            .apply_intent(intent.id)
            .map_err(|error| step_failure("apply", error))?;
        if applied.intent.state != IntentState::Applied {
            return Err(step_failure(
                "apply",
                Error::Invalid(format!(
                    "intent #{} ended in {:?}, not applied",
                    intent.id, applied.intent.state
                )),
            ));
        }
        if applied.sequences.is_empty() {
            return Err(step_failure(
                "apply",
                Error::Invalid(format!(
                    "intent #{} applied without creating a sequence",
                    intent.id
                )),
            ));
        }
        let sequences = applied
            .sequences
            .iter()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        report.pass(
            "apply",
            format!("intent #{} -> sequence(s) {sequences}", applied.intent.id),
        );
        record_outputs(
            run,
            index,
            &plans,
            applied.intent.id,
            applied.intent.state,
            Some(&applied.sequences),
        );
    }
    Ok(())
}

fn expectation_count(intent: &Intent) -> usize {
    intent.expectations.len()
        + intent
            .alternate
            .as_ref()
            .map_or(0, |work| work.expectations.len())
}

fn review(
    context: &mut ExpertContext,
    intent: &Intent,
    report: &mut CertificationReport,
) -> Result<EvidenceBundle, StepFailure> {
    let before_revision = context.revision();
    let before_project = context
        .show()
        .map_err(|error| step_failure("review", error))?;
    let evidence =
        review_evidence(context, intent.id).map_err(|error| step_failure("review", error))?;
    let after_project = context
        .show()
        .map_err(|error| step_failure("review", error))?;
    if context.revision() != before_revision || after_project != before_project {
        return Err(step_failure(
            "review",
            Error::Invalid("intent preview mutated the project".into()),
        ));
    }
    validate_review(context, intent, &evidence).map_err(|error| step_failure("review", error))?;
    report.pass("review", review_detail(&evidence));
    Ok(evidence)
}

fn validate_review(
    context: &ExpertContext,
    intent: &Intent,
    evidence: &EvidenceBundle,
) -> Result<(), Error> {
    let provenance = &evidence.provenance;
    if provenance.intent != intent.id
        || provenance.expert != context.manifest().name
        || provenance.expert_version != context.manifest().version
        || provenance.actor != *context.actor()
        || provenance.base_revision != intent.base_revision
    {
        return Err(Error::Invalid(
            "preview evidence provenance does not match the proposal".into(),
        ));
    }
    let mut expected: Vec<&str> = intent
        .expectations
        .iter()
        .map(|expectation| expectation.expect.name())
        .chain(
            intent
                .alternate
                .iter()
                .flat_map(|work| work.expectations.iter())
                .map(|expectation| expectation.expect.name()),
        )
        .collect();
    if expected.is_empty() {
        return Err(Error::Invalid(
            "proposal carries no expectation to review".into(),
        ));
    }
    let mut actual: Vec<&str> = evidence
        .expectations
        .iter()
        .map(|verdict| verdict.outcome.check.as_str())
        .collect();
    expected.sort_unstable();
    actual.sort_unstable();
    if expected != actual {
        return Err(Error::Invalid(format!(
            "preview evidence has verdict(s) {actual:?} for expectation(s) {expected:?}"
        )));
    }
    for verdict in &evidence.expectations {
        if verdict.outcome.result != CheckResult::Pass {
            let detail = verdict
                .outcome
                .detail
                .as_deref()
                .map(|detail| format!(": {detail}"))
                .unwrap_or_default();
            return Err(Error::Invalid(format!(
                "expectation {} on sequence #{} returned {:?}{detail}",
                verdict.outcome.check, verdict.sequence, verdict.outcome.result
            )));
        }
    }
    if evidence.diff.sequences.is_empty() {
        return Err(Error::Invalid(
            "preview evidence diff carries no changed sequence".into(),
        ));
    }
    let refs = &evidence.refs;
    if refs.stills.is_empty()
        && refs.contact_sheet.is_none()
        && refs.audio_summary.is_empty()
        && refs.reports.is_empty()
    {
        return Err(Error::Invalid(
            "preview evidence carries no bounded review references".into(),
        ));
    }
    Ok(())
}

fn review_detail(evidence: &EvidenceBundle) -> String {
    let refs = &evidence.refs;
    format!(
        "{} expectation(s) pass · {} changed sequence(s) · {} still(s) · {} audio summary(ies) · {} report ref(s)",
        evidence.expectations.len(),
        evidence.diff.sequences.len(),
        refs.stills.len(),
        refs.audio_summary.len(),
        refs.reports.len()
    )
}

fn record_run(
    context: &mut ExpertContext,
    run: &mut Run,
    report: &mut CertificationReport,
) -> Result<(), StepFailure> {
    let run_path = run.path();
    run.finish(RunStatus::Applied, context.revision())
        .map_err(|error| step_failure("record", error))?;
    let bytes = context
        .artifacts()
        .read(&run_path)
        .map_err(|error| step_failure("record", error))?;
    let stored: RunRecord = serde_json::from_slice(&bytes)
        .map_err(|error| step_failure("record", Error::Invalid(format!("run record: {error}"))))?;
    if stored.status != RunStatus::Applied {
        return Err(step_failure(
            "record",
            Error::Invalid(format!("run record has status {:?}", stored.status)),
        ));
    }
    if stored.outputs.len() != report.evidence.len() * 2 || stored.outputs.is_empty() {
        return Err(step_failure(
            "record",
            Error::Invalid(format!(
                "run record has {} output(s) for {} reviewed clip(s)",
                stored.outputs.len(),
                report.evidence.len()
            )),
        ));
    }
    if stored.evidence.len() != report.evidence.len() {
        return Err(step_failure(
            "record",
            Error::Invalid(format!(
                "run record has {} evidence bundle(s) for {} reviewed clip(s)",
                stored.evidence.len(),
                report.evidence.len()
            )),
        ));
    }
    report.final_revision = context.revision();
    report.run_path = Some(run_path.clone());
    report.run = Some(stored);
    report.pass(
        "record",
        format!("{run_path} + certifications/{}.json", run.id()),
    );
    Ok(())
}

fn failed_report(
    context: &mut ExpertContext,
    run: &mut Run,
    mut report: CertificationReport,
    failure: StepFailure,
) -> Result<CertificationReport, Error> {
    report.fail(failure.step, failure.error.to_string());
    run.finish(RunStatus::Failed, context.revision())?;
    report.final_revision = context.revision();
    report.run_path = Some(run.path());
    report.run = Some(run.record().clone());
    save_certification(context.artifacts(), run.id(), &report)?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::expect::{CheckOutcome, CheckResult};
    use nle_core::{
        Anchor, AnnotationStatus, ClipPoint, EvidenceDiff, EvidenceProvenance, EvidenceRefs,
        Expectation, ExpectationVerdict, IntentExpectation, IntentWork, PlayheadEvidence, Seconds,
    };
    use nle_expert_kit::{FakeNile, Manifest};
    use serde_json::json;

    fn manifest() -> Manifest {
        serde_json::from_value(json!({
            "schema": "nile.expert/1",
            "name": "clip",
            "version": "0.1.0",
            "entrypoints": {"cli": "clipgen", "skill": "skill/SKILL.md"},
            "protocol": {"min": 5, "requires": ["intent.*"]},
            "permissions": {"state": "experts/clip"}
        }))
        .expect("manifest")
    }

    fn expectation() -> IntentExpectation {
        IntentExpectation {
            anchor: Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(0),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
            },
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        }
    }

    #[test]
    fn review_requires_a_verdict_per_expectation() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let mut context =
            ExpertContext::from_handler(manifest(), dir.path(), FakeNile::new(7)).expect("context");
        let alternate = IntentWork {
            sequence_plan: None,
            sequence: 1,
            actions: Vec::new(),
            expectations: vec![expectation()],
            scope: Default::default(),
            payload: serde_json::Value::Null,
        };
        let draft = context
            .draft(1, "dual")
            .expectation(expectation())
            .alternate(alternate);
        let intent = context.propose(draft).expect("propose");
        let evidence = EvidenceBundle {
            provenance: EvidenceProvenance {
                intent: intent.id,
                expert: "clip".into(),
                expert_version: "0.1.0".into(),
                actor: context.actor().clone(),
                base_revision: intent.base_revision,
                created: 1,
            },
            diff: EvidenceDiff {
                sequences: Vec::new(),
                playhead: PlayheadEvidence {
                    sequence_before: 1,
                    sequence_after: 1,
                    before: Seconds::from_integer(0),
                    anchor: None,
                    explicit: None,
                    after: Seconds::from_integer(0),
                    moved: false,
                },
            },
            expectations: vec![ExpectationVerdict {
                sequence: 1,
                outcome: CheckOutcome {
                    id: 1,
                    check: "cam".into(),
                    status: AnnotationStatus::Open,
                    result: CheckResult::Pass,
                    span: None,
                    frames: None,
                    detail: None,
                },
            }],
            refs: EvidenceRefs::default(),
        };
        let error = validate_review(&context, &intent, &evidence)
            .expect_err("the alternate expectation needs a verdict");
        assert!(error.to_string().contains("verdict"), "{error}");
    }
}
