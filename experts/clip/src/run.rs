//! One-command clip run: plan every selected clip and apply it directly.
//!
//! The run is the post-review unit. It captures the source sequence once,
//! rebuilds each clip against the live revision, reviews the intent preview
//! evidence, applies each dual-aspect intent as derived sequences, and
//! records the prompt-to-sequence mapping and evidence in the kit run ledger.
//! `--propose-only` stops after proposing the intents. Rendering belongs to
//! nile and is not called here.

use nle_core::{EvidenceBundle, Intent, IntentState};
use nle_expert_kit::{ContextError, ExpertContext, RunOutput, RunRecord, RunStatus, begin_run};
use nle_protocol::{ClientError, REVISION_CONFLICT, RpcError};
use serde::Serialize;
use serde_json::json;

use crate::candidate::SelectOptions;
use crate::error::Error;
use crate::plan::{PlanPair, draft_for_plans, plan, preflight};
use crate::source::read_selection;

/// Inputs for one clip run.
#[derive(Debug, Clone)]
pub struct RunOptions {
    /// The caller's instruction; recorded on the run.
    pub prompt: String,
    /// Stop after proposing the intents instead of applying them.
    pub propose_only: bool,
    /// Planner options (selection and preparation inputs).
    pub options: SelectOptions,
}

/// The JSON summary printed by `clipgen run`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct RunSummary {
    /// Workspace-relative run ledger path (`runs/<id>.json`).
    pub run_path: String,
    /// The persisted run record.
    pub run: RunRecord,
}

/// Number of clips the selected path will plan.
pub(crate) fn clip_count(
    context: &mut ExpertContext,
    options: &SelectOptions,
) -> Result<usize, Error> {
    if !options.use_selection {
        return Ok(1);
    }
    Ok(
        match read_selection(context, options.selection_path.as_deref())? {
            Some(selection) => selection.clips.len(),
            None => 1,
        },
    )
}

/// Build one dual-aspect draft, propose it and require expectations.
pub(crate) fn proposal_for_clip(
    context: &mut ExpertContext,
    options: &SelectOptions,
) -> Result<(PlanPair, Intent), Error> {
    let plans = plan(context, options)?;
    let draft = draft_for_plans(context, &plans)?;
    let intent = context.propose(draft)?;
    let primary = intent.expectations.len();
    let alternate = intent
        .alternate
        .as_ref()
        .map_or(0, |work| work.expectations.len());
    if primary == 0 || (intent.alternate.is_some() && alternate == 0) {
        return Err(Error::Invalid(
            "the clip proposal carries no expectation".into(),
        ));
    }
    Ok((plans, intent))
}

/// Preview the proposal and return the evidence the expert reviews.
pub(crate) fn review_evidence(
    context: &mut ExpertContext,
    intent: u64,
) -> Result<EvidenceBundle, Error> {
    let preview = context.preview_intent(intent)?;
    preview.evidence.ok_or(Error::MissingEvidence)
}

/// Run the clip pipeline over every selected candidate.
pub fn run(context: &mut ExpertContext, options: &RunOptions) -> Result<RunSummary, Error> {
    let project = context.show()?;
    preflight(&project)?;
    let source_sequence = (!project.sequences.is_empty()).then(|| project.active_id());
    let count = clip_count(context, &options.options)?;
    if count == 0 {
        return Err(Error::NoSelectionCandidate);
    }
    let mut run = begin_run(context, options.prompt.clone(), source_sequence)?;
    let result = (|| -> Result<(), Error> {
        for index in 0..count {
            let mut opts = options.options.clone();
            opts.selection_index = index;
            let mut attempts = 0;
            loop {
                attempts += 1;
                if let Some(source) = source_sequence {
                    context.use_sequence(source)?;
                }
                let (plans, intent) = proposal_for_clip(context, &opts)?;
                let evidence = review_evidence(context, intent.id)?;
                if options.propose_only {
                    let state = intent.state;
                    run.record_evidence(intent.id, evidence);
                    record_outputs(&mut run, index, &plans, intent.id, state, None);
                    break;
                }
                match context.apply_intent(intent.id) {
                    Ok(applied) => {
                        run.record_evidence(applied.intent.id, evidence);
                        record_outputs(
                            &mut run,
                            index,
                            &plans,
                            applied.intent.id,
                            applied.intent.state,
                            Some(&applied.sequences),
                        );
                        break;
                    }
                    Err(error) if is_conflict(&error) && attempts < 4 => {
                        context.refresh()?;
                        continue;
                    }
                    Err(error) => {
                        return Err(record_failed_apply(
                            &mut run,
                            intent.id,
                            evidence,
                            error.into(),
                        ));
                    }
                }
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let _ = run.finish(RunStatus::Failed, context.revision());
        return Err(error);
    }
    let status = if options.propose_only {
        RunStatus::Proposed
    } else {
        RunStatus::Applied
    };
    run.finish(status, context.revision())?;
    Ok(RunSummary {
        run_path: run.path(),
        run: run.record().clone(),
    })
}

/// Append the dual-aspect outputs for one proposed/applied clip.
pub(crate) fn record_outputs(
    run: &mut nle_expert_kit::Run,
    index: usize,
    plans: &PlanPair,
    intent: u64,
    state: IntentState,
    sequences: Option<&[u32]>,
) {
    let number = index + 1;
    run.add_output(RunOutput {
        label: format!("clip_{number:02}:9x16"),
        intent,
        sequence: sequences.and_then(|ids| ids.first().copied()),
        state,
        data: json!({
            "clip": number,
            "aspect": "9x16",
            "title": plans.portrait.title,
            "candidate": plans.portrait.candidate.label(),
            "source_sequence": plans.portrait.source_sequence,
        }),
    });
    run.add_output(RunOutput {
        label: format!("clip_{number:02}:16x9"),
        intent,
        sequence: sequences.and_then(|ids| ids.get(1).copied()),
        state,
        data: json!({
            "clip": number,
            "aspect": "16x9",
            "title": plans.landscape.title,
            "candidate": plans.landscape.candidate.label(),
            "source_sequence": plans.landscape.source_sequence,
        }),
    });
}

fn is_conflict(error: &ContextError) -> bool {
    matches!(
        error,
        ContextError::Client(ClientError::Server(RpcError { code, .. })) if *code == REVISION_CONFLICT
    )
}

/// Keep the evidence a failed apply reviewed on the failed run record.
fn record_failed_apply(
    run: &mut nle_expert_kit::Run,
    intent: u64,
    evidence: EvidenceBundle,
    error: Error,
) -> Error {
    run.record_evidence(intent, evidence);
    error
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{
        Actor, EvidenceDiff, EvidenceProvenance, EvidenceRefs, PlayheadEvidence, Seconds,
    };
    use nle_expert_kit::{FakeNile, Manifest, RunStatus, begin_run};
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

    fn sample_evidence(intent: u64) -> EvidenceBundle {
        EvidenceBundle {
            provenance: EvidenceProvenance {
                intent,
                expert: "clip".into(),
                expert_version: "0.1.0".into(),
                actor: Actor::Agent("clip/0.1.0".into()),
                base_revision: 7,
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
            expectations: Vec::new(),
            refs: EvidenceRefs::default(),
        }
    }

    #[test]
    fn missing_preview_evidence_is_refused() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let mut context =
            ExpertContext::from_handler(manifest(), dir.path(), FakeNile::new(7)).expect("context");
        let intent = context
            .propose(context.draft(1, "no evidence"))
            .expect("propose");
        let error = review_evidence(&mut context, intent.id).expect_err("missing evidence");
        assert!(matches!(error, Error::MissingEvidence), "{error:?}");
    }

    #[test]
    fn failed_apply_records_reviewed_evidence() {
        let dir = tempfile::tempdir().expect("temp workspace");
        let context =
            ExpertContext::from_handler(manifest(), dir.path(), FakeNile::new(7)).expect("context");
        let mut run = begin_run(&context, "failed apply", Some(1)).expect("begin run");
        let error = record_failed_apply(
            &mut run,
            43,
            sample_evidence(43),
            Error::Invalid("apply refused".into()),
        );
        assert!(matches!(error, Error::Invalid(_)));
        run.finish(RunStatus::Failed, context.revision())
            .expect("finish failed run");
        let recorded = &run.record().evidence;
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].intent, 43);
        assert_eq!(recorded[0].preview.provenance.intent, 43);
    }
}
