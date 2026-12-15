//! `nile intent`: the human side of the expert hand-off.
//!
//! List/show are reads. Approve/skip/reject write only the intent store;
//! apply is the one project write, through `Session::apply_intent` so the CAS,
//! one-undo-batch and save rules match `nile serve`.

use std::path::Path;

use anyhow::Result;

use nle_core::{Actor, Intent, IntentState};

use crate::session::Session;
use crate::{say, say_err};

use crate::IntentCmd;

pub(crate) fn cmd_intent(project_path: &Path, action: &IntentCmd) -> Result<()> {
    // List/show are reads: load without the legacy sidecar copy-in so a read
    // cannot create `.nile/`.
    let mut session = match action {
        IntentCmd::Ls { .. } | IntentCmd::Show { .. } => Session::load_readonly(project_path)?,
        _ => Session::load(project_path)?,
    };
    match action {
        IntentCmd::Ls { json, sequence } => {
            let summaries = session.list_intents(*sequence)?;
            if *json {
                let intents: Result<Vec<Intent>> = summaries
                    .iter()
                    .map(|summary| session.get_intent(summary.id).map_err(Into::into))
                    .collect();
                say!("{}", serde_json::to_string_pretty(&intents?)?);
                return Ok(());
            }
            if summaries.is_empty() {
                say!("no intents");
                return Ok(());
            }
            for intent in summaries {
                let alternate = intent
                    .alternate
                    .as_ref()
                    .map(|work| {
                        let target = if work.sequence == 0 {
                            "new".to_string()
                        } else {
                            format!("seq {}", work.sequence)
                        };
                        let plan = if work.sequence_plan {
                            " · sequence step"
                        } else {
                            ""
                        };
                        format!(
                            " · alt {target}: {} action(s), {} expectation(s){plan}",
                            work.actions, work.expectations
                        )
                    })
                    .unwrap_or_default();
                say!(
                    "#{} {:<9} {}/{} seq {:<3} {} · {} action(s) · {} expectation(s){} · {}",
                    intent.id,
                    state_label(intent.state),
                    intent.expert,
                    intent.expert_version,
                    intent.sequence,
                    intent.title,
                    intent.actions,
                    intent.expectations,
                    alternate,
                    approval_label(&intent.approval, intent.state)
                );
            }
            Ok(())
        }
        IntentCmd::Show { id, json } => {
            let intent = session.get_intent(*id)?;
            if *json {
                say!("{}", serde_json::to_string_pretty(&intent)?);
                return Ok(());
            }
            print_intent(&intent);
            Ok(())
        }
        IntentCmd::Approve { id } => {
            let intent = session.approve_intent(*id, Actor::Human)?;
            say!("✓ intent #{} approved by human", intent.id);
            Ok(())
        }
        IntentCmd::Skip { id, policy, reason } => {
            let actor = match policy {
                Some(id) => Actor::Policy(id.clone()),
                None => Actor::Human,
            };
            let intent = session.skip_intent(*id, actor, policy.clone(), reason)?;
            say!(
                "✓ intent #{} skipped by {} — {}",
                intent.id,
                actor_label(&intent.approval.by),
                intent.approval.reason
            );
            Ok(())
        }
        IntentCmd::Reject { id, reason } => {
            let intent = session.reject_intent(*id, Actor::Human, reason)?;
            say!("✓ intent #{} rejected", intent.id);
            Ok(())
        }
        IntentCmd::Apply { id, base_revision } => {
            let revision = (*base_revision).unwrap_or_else(|| session.revision());
            let applied = session.apply_intent(*id, revision)?;
            for warning in &applied.warnings {
                say_err!("{warning}");
            }
            if applied.outcome.changed {
                say!(
                    "✓ intent #{} applied — {}",
                    applied.intent.id,
                    applied.outcome.desc
                );
            } else {
                say!(
                    "✓ intent #{} applied — no project change",
                    applied.intent.id
                );
            }
            Ok(())
        }
    }
}

fn print_intent(intent: &Intent) {
    say!(
        "intent #{} [{}] {}/{} → sequence {}",
        intent.id,
        state_label(intent.state),
        intent.expert,
        intent.expert_version,
        intent.sequence
    );
    if !intent.title.is_empty() {
        say!("  {}", intent.title);
    }
    if !intent.brief.is_empty() {
        say!("  {}", intent.brief);
    }
    if let Some(plan) = &intent.sequence_plan {
        say!(
            "  plan: {}",
            serde_json::to_string(plan).unwrap_or_default()
        );
    }
    if !intent.actions.is_empty() {
        say!("  actions:");
        for action in &intent.actions {
            say!(
                "    - {}",
                serde_json::to_string(action).unwrap_or_else(|_| "?".into())
            );
        }
    }
    if !intent.expectations.is_empty() {
        say!("  expectations: {}", intent.expectations.len());
    }
    if let Some(work) = &intent.alternate {
        let target = if work.sequence == 0 {
            "new sequence".to_string()
        } else {
            format!("sequence {}", work.sequence)
        };
        say!("  alternate ({target}):");
        if let Some(plan) = &work.sequence_plan {
            say!(
                "    plan: {}",
                serde_json::to_string(plan).unwrap_or_default()
            );
        }
        if !work.actions.is_empty() {
            say!("    actions:");
            for action in &work.actions {
                say!(
                    "      - {}",
                    serde_json::to_string(action).unwrap_or_else(|_| "?".into())
                );
            }
        }
        if !work.expectations.is_empty() {
            say!("    expectations: {}", work.expectations.len());
        }
        if !work.payload.is_null() {
            say!(
                "    payload: {}",
                serde_json::to_string(&work.payload).unwrap_or_default()
            );
        }
    }
    if !intent.artifacts.is_empty() {
        say!("  artifacts:");
        for artifact in &intent.artifacts {
            say!(
                "    - {} · {} bytes · {}",
                artifact.name,
                artifact.bytes,
                artifact.path
            );
        }
    }
    if !intent.payload.is_null() {
        say!(
            "  payload: {}",
            serde_json::to_string(&intent.payload).unwrap_or_default()
        );
    }
    say!(
        "  approval: {} · base revision {}",
        approval_label(&intent.approval, intent.state),
        intent.base_revision
    );
}

fn state_label(state: IntentState) -> &'static str {
    match state {
        IntentState::Draft => "draft",
        IntentState::Proposed => "proposed",
        IntentState::Approved => "approved",
        IntentState::Applied => "applied",
        IntentState::Rejected => "rejected",
        IntentState::Superseded => "superseded",
    }
}

fn approval_label(approval: &nle_core::Approval, state: IntentState) -> String {
    if approval.skipped {
        format!(
            "skipped by {}{}",
            actor_label(&approval.by),
            approval
                .policy
                .as_deref()
                .map(|policy| format!(" ({policy})"))
                .unwrap_or_default()
        )
    } else if state == IntentState::Approved || state == IntentState::Applied {
        format!("approved by {}", actor_label(&approval.by))
    } else if !approval.required {
        "not required".to_string()
    } else {
        "needs approval".to_string()
    }
}

fn actor_label(actor: &Actor) -> String {
    match actor {
        Actor::Human => "human".to_string(),
        Actor::Agent(name) => format!("agent:{name}"),
        Actor::Analysis(name) => format!("analysis:{name}"),
        Actor::Policy(name) => format!("policy:{name}"),
    }
}
