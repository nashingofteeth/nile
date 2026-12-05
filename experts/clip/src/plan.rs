//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

use nle_core::{Action, Intent, IntentExpectation, IntentScope, IntentSequence, Project, Seconds};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::angles::{AngleSpan, plan_angles};
use crate::candidate::{Candidate, SelectOptions, select_candidate};
use crate::crop_plan::{CropProvenance, crop_provenance, plan_crop_keys};
use crate::error::Error;
use crate::frames::{FrameSet, read_frames};
use crate::judge::{plan_judged_angles_full, read_judge_reply};
use crate::judge_live::{judge_cameras, judge_prompt, run_live_judge};
use crate::pins_apply::apply as apply_corrections;
use crate::source::{candidate_from_selection, read_selection};
use crate::visual::{PerCam, read_per_cam};

/// The opaque payload schema carried by an intent.
pub const PLAN_SCHEMA: &str = "clip.plan/4";

/// A complete, reviewable proposal before it becomes an intent.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipPlan {
    /// Payload schema, [`PLAN_SCHEMA`].
    pub schema: String,
    /// Human-facing intent title.
    pub title: String,
    /// Why this candidate won.
    pub brief: String,
    /// The chosen transcript run.
    pub candidate: Candidate,
    /// The crop product and why the pan was shaped this way, when requested.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop: Option<CropProvenance>,
    /// Camera spans when the plan cuts between angles; empty for one window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub angles: Vec<crate::angles::AngleSpan>,
    /// Source sequence the derive reads, when the project has one.
    pub source_sequence: Option<u32>,
    /// The sequence create/derive step applied before the actions.
    pub sequence_plan: IntentSequence,
    /// Target sequence for `intent.propose`; zero only for a create plan.
    pub target_sequence: u32,
    /// The predicted id of the pasted clip, used by the expectation anchor.
    pub clip_id: u32,
    /// The 0-based video track the actions address.
    pub track: usize,
    /// Claimed ranges: the source window read and the base-track timeline
    /// range the derive replaces.
    pub scope: IntentScope,
    /// Ordered catalog actions (delete base material, add the clip, crop).
    pub actions: Vec<Action>,
    /// One expectation attached when the intent applies.
    pub expectation: IntentExpectation,
}

/// An intent plus the plan that produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanProposal {
    /// The stored proposal.
    pub intent: Intent,
    /// The exact plan carried in the intent payload.
    pub plan: ClipPlan,
}

pub use crate::preflight::{preflight, preflight_sequence};

/// Read the project and its transcripts, pick a candidate, and build a plan.
///
/// A mined `selections/selection.json` wins over the deterministic picker: it
/// is the expert's editorial output, while the picker is the no-model fallback.
/// `SelectOptions::use_selection` (CLI `--no-selection`) forces the fallback.
pub fn plan(context: &mut ExpertContext, options: &SelectOptions) -> Result<ClipPlan, Error> {
    let project = context.show()?;
    preflight(&project)?;
    let transcripts = context.transcripts()?;
    let selection = if options.use_selection {
        read_selection(context, options.selection_path.as_deref())?
    } else {
        None
    };
    let mut candidate = match selection {
        Some(selection) => {
            candidate_from_selection(&selection, &project, context.project_root(), &transcripts)?
        }
        None => select_candidate(&project, &transcripts, options)?,
    };
    if let Some(corrections) = &options.corrections {
        crate::pins::adjust_candidate(&project, &mut candidate, corrections);
    }
    let active = (!project.sequences.is_empty()).then(|| project.active_id());
    let crop = options
        .corrections
        .as_ref()
        .and_then(|corrections| corrections.crop_for(active));
    let anchors = options
        .corrections
        .as_ref()
        .map(|corrections| corrections.crop_anchors_for(active, candidate.asset))
        .unwrap_or_default();
    let keys = plan_crop_keys(
        context,
        options.crop_analysis.as_ref(),
        &candidate,
        &project,
        crop,
        &anchors,
    )?;
    let angles = planned_angles(&project, &candidate, options)?;
    let mut plan = build_plan_with_angles(&project, candidate, angles, keys)?;
    if let Some(hash) = options.crop_analysis.as_ref() {
        let crop = crop_provenance(hash, &plan);
        plan.brief = format!("{} Crop: {}.", plan.brief, crop.basis);
        plan.crop = Some(crop);
    }
    Ok(plan)
}

/// Choose angle spans: judge fixture when present, deterministic fallback.
pub(crate) fn planned_angles(
    project: &Project,
    candidate: &Candidate,
    options: &SelectOptions,
) -> Result<Vec<AngleSpan>, Error> {
    if !options.angles {
        return Ok(Vec::new());
    }
    let per_cam = match &options.per_cam {
        Some(path) => read_per_cam(path)?,
        None => PerCam::new(),
    };
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => FrameSet::new(),
    };
    let reply = if let Some(path) = &options.angle_fixture {
        Some(read_judge_reply(path)?)
    } else if let Some(judge) = &options.judge {
        // No scored/covering camera means no row to judge; run the
        // deterministic plan instead of asking the model about an empty sheet.
        if judge_cameras(project, candidate, &per_cam).is_empty() {
            None
        } else {
            let prompt = judge_prompt(
                project,
                candidate,
                &per_cam,
                &frames,
                options.face_cam,
                options.work_cams,
                &options.directives,
            );
            Some(run_live_judge(judge, &prompt)?)
        }
    } else {
        None
    };
    let judged = match &reply {
        Some(reply) => plan_judged_angles_full(
            project,
            candidate,
            reply,
            &per_cam,
            options.work_cams,
            &frames,
            options.face_cam,
        ),
        None => Vec::new(),
    };
    let spans = if judged.is_empty() {
        plan_angles(project, candidate, options.angle_hold)
    } else {
        judged
    };
    Ok(match &options.corrections {
        Some(corrections) => apply_corrections(project, candidate, &spans, corrections),
        None => spans,
    })
}

/// Turn a judge reply into angle spans with the deterministic default roles.
pub fn plan_judged_angles(
    project: &Project,
    candidate: &Candidate,
    reply: &crate::judge::JudgeReply,
    _hold: Seconds,
) -> Vec<AngleSpan> {
    plan_judged_angles_full(
        project,
        candidate,
        reply,
        &PerCam::new(),
        [2, 3],
        &FrameSet::new(),
        1,
    )
}

/// The judge planner with per-camera scores, without per-frame rows.
#[cfg(test)]
pub(crate) fn plan_judged_angles_with(
    project: &Project,
    candidate: &Candidate,
    reply: &crate::judge::JudgeReply,
    per_cam: &PerCam,
    work_cams: [u32; 2],
) -> Vec<AngleSpan> {
    plan_judged_angles_full(
        project,
        candidate,
        reply,
        per_cam,
        work_cams,
        &FrameSet::new(),
        1,
    )
}

/// Read the expert's selection, treating an absent file as "no selection".
pub use crate::plan_build::{build_plan, build_plan_with_angles, build_plan_with_crop, propose};

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;
