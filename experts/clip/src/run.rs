//! One-command clip run: plan every selected clip and apply it directly.
//!
//! The run is the post-review unit. It captures the source sequence once,
//! rebuilds each clip against the live revision, applies each dual-aspect
//! intent as derived sequences, and records the prompt-to-sequence mapping in
//! the kit run ledger. `--propose-only` stops after proposing the intents.
//! Rendering belongs to nile and is not called here.

use nle_core::IntentState;
use nle_expert_kit::{ContextError, ExpertContext, RunOutput, RunRecord, RunStatus, begin_run};
use nle_protocol::{ClientError, REVISION_CONFLICT, RpcError};
use serde::Serialize;
use serde_json::json;

use crate::candidate::SelectOptions;
use crate::error::Error;
use crate::plan::{draft_for_plans, plan, preflight};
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

/// Run the clip pipeline over every selected candidate.
pub fn run(context: &mut ExpertContext, options: &RunOptions) -> Result<RunSummary, Error> {
    let project = context.show()?;
    preflight(&project)?;
    let source_sequence = (!project.sequences.is_empty()).then(|| project.active_id());
    let count = if options.options.use_selection {
        match read_selection(context, options.options.selection_path.as_deref())? {
            Some(selection) => selection.clips.len(),
            None => 1,
        }
    } else {
        1
    };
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
                let plans = plan(context, &opts)?;
                let draft = draft_for_plans(context, &plans)?;
                let intent = context.propose(draft)?;
                if options.propose_only {
                    let state = intent.state;
                    record_outputs(&mut run, index, &plans, intent.id, state, None);
                    break;
                }
                match context.apply_intent(intent.id) {
                    Ok(applied) => {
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
                    Err(error) => return Err(error.into()),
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

fn record_outputs(
    run: &mut nle_expert_kit::Run,
    index: usize,
    plans: &crate::PlanPair,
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
