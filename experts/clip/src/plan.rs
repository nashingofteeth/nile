//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

use nle_core::{
    Action, Intent, IntentExpectation, IntentScope, IntentSequence, Project, Seconds, secs_f64,
};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::angles::{AngleSpan, plan_angles};
use crate::candidate::{Candidate, SelectOptions, select_candidate};
use crate::crop_plan::{CropHint, CropProvenance, crop_provenance, plan_crop_keys};
use crate::error::Error;
use crate::frames::{FrameSet, read_frames};
use crate::judge::{plan_judged_angles_full, read_judge_reply};
use crate::judge_live::{judge_cameras, judge_prompt, run_live_judge};
use crate::pins_apply::apply as apply_corrections;
use crate::source::{candidate_from_selection, read_selection};
use crate::speakers::{Side, dominant_side, read_turns, speaker_side_map};
use crate::subjects::{Seats, Subjects, read_subjects, subjects_from_frames};
use crate::visual::{PerCam, read_per_cam};

/// The opaque payload schema carried by an intent.
pub const PLAN_SCHEMA: &str = "clip.plan/8";

/// Which deliverable a plan renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Aspect {
    /// The source sequence's aspect, uncropped.
    #[serde(rename = "16x9")]
    Landscape,
    /// The 9:16 deliverable, keyed or centre-cropped.
    #[default]
    #[serde(rename = "9x16")]
    Portrait,
}

impl Aspect {
    /// The file/label spelling: `16x9` or `9x16`.
    pub fn label(self) -> &'static str {
        match self {
            Self::Landscape => "16x9",
            Self::Portrait => "9x16",
        }
    }
}

/// A dual-aspect proposal: one landscape and one portrait plan from the same
/// candidate, crop analysis and angle cut.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct PlanPair {
    /// The source-aspect plan.
    pub landscape: ClipPlan,
    /// The 9:16 plan.
    pub portrait: ClipPlan,
}

/// One dual-aspect intent and the two plans it carries. The portrait plan is
/// the primary intent work; the landscape plan is the alternate.
#[derive(Debug, Clone, PartialEq)]
pub struct ProposalPair {
    /// The stored intent (portrait primary, landscape alternate).
    pub intent: Intent,
    /// The source-aspect plan.
    pub landscape: ClipPlan,
    /// The 9:16 plan.
    pub portrait: ClipPlan,
    /// The primary plan (same as `portrait`), for single-aspect callers.
    pub plan: ClipPlan,
}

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
    /// Which deliverable this plan renders.
    #[serde(default)]
    pub aspect: Aspect,
    /// The mic segment composed under the clip, when the source sequence has
    /// a separate audio track.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<PlannedAudio>,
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

/// The audio composed under the clip in the derived sequence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedAudio {
    /// 0-based audio track in the derived sequence.
    pub track: usize,
    /// One timeline-contiguous piece per whole-frame overlap; a single-part
    /// mic is one part, a split mic contributes one part per overlapping
    /// clip. Together the parts tile `[0, candidate duration)`; a sub-frame
    /// sliver has no whole frame and is folded into the next boundary.
    pub parts: Vec<PlannedAudioPart>,
}

/// One source-audio piece placed under the clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PlannedAudioPart {
    /// Pooled mic asset.
    pub asset: u32,
    /// Mic file name for the brief/report.
    pub asset_name: String,
    /// Source start in the mic asset.
    #[serde(with = "nle_core::time::rational_ser")]
    pub source_start: Seconds,
    /// Source end in the mic asset.
    #[serde(with = "nle_core::time::rational_ser")]
    pub source_end: Seconds,
    /// Timeline start in the derived sequence.
    #[serde(with = "nle_core::time::rational_ser")]
    pub timeline_start: Seconds,
    /// Timeline end in the derived sequence.
    #[serde(with = "nle_core::time::rational_ser")]
    pub timeline_end: Seconds,
    /// Playback rate relative to the mic source. A base clip at 2× is pasted
    /// at 1×, so the mic is retimed by the same factor to stay in sync.
    #[serde(with = "nle_core::time::rational_ser")]
    pub speed: Seconds,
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
pub fn plan(context: &mut ExpertContext, options: &SelectOptions) -> Result<PlanPair, Error> {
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
    let hint = planned_speaker_crop(&project, &candidate, options)?;
    let keys = plan_crop_keys(
        context,
        options.crop_analysis.as_ref(),
        &candidate,
        &project,
        crop,
        &anchors,
        hint,
    )?;
    let angles = planned_angles(&project, &candidate, options)?;
    // The landscape deliverable never needs the crop, so compute the keys
    // once and give them only to the portrait plan.
    let landscape = crate::plan_build::build_plan_with_angles_aspect(
        &project,
        candidate.clone(),
        angles.clone(),
        Vec::new(),
        Aspect::Landscape,
    )?;
    let mut portrait = crate::plan_build::build_plan_with_angles_aspect(
        &project,
        candidate,
        angles,
        keys,
        Aspect::Portrait,
    )?;
    if let Some(hash) = options.crop_analysis.as_ref() {
        let crop = crop_provenance(hash, &portrait);
        portrait.brief = format!("{} Crop: {}.", portrait.brief, crop.basis);
        portrait.crop = Some(crop);
    }
    Ok(PlanPair {
        landscape,
        portrait,
    })
}

/// The speaker side for the candidate window and the matching show seat.
///
/// Both are `None` without `--turns`, below the confidence floor, or when the
/// dominant turn is off screen. A seat also needs the candidate's camera to be
/// named in a `CAM n` group.
fn planned_speaker_crop(
    project: &Project,
    candidate: &Candidate,
    options: &SelectOptions,
) -> Result<CropHint, Error> {
    let Some(path) = &options.turns else {
        return Ok(CropHint::default());
    };
    let turns = read_turns(path)?;
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => FrameSet::new(),
    };
    let map = speaker_side_map(&turns, &frames, &options.speaker_pins);
    let side = dominant_side(
        &turns,
        &map,
        secs_f64(&candidate.start),
        secs_f64(&candidate.end),
    );
    let show = match &options.subjects {
        Some(path) => Some(read_subjects(path)?),
        None => None,
    };
    let seat_for =
        |side: Side| candidate_seat(project, candidate, &frames, options, side, show.as_ref());
    let seat = side.and_then(seat_for);
    let mut timeline = Vec::new();
    if side.is_some() {
        for turn in &turns {
            if !turn.start.is_finite() || !turn.end.is_finite() {
                continue;
            }
            if turn.end <= secs_f64(&candidate.start) || turn.start >= secs_f64(&candidate.end) {
                continue;
            }
            let Some(turn_side) = map.side_map.get(&turn.speaker).copied() else {
                continue;
            };
            let Some(turn_seat) = seat_for(turn_side) else {
                continue;
            };
            let at = Seconds::from_integer(0).max(Seconds::from_integer(0));
            let at = at
                + Seconds::from_integer(0)
                + seconds_from_f64(turn.start.max(secs_f64(&candidate.start)))
                - candidate.start;
            if timeline
                .last()
                .is_none_or(|(_, previous): &(Seconds, f64)| *previous != turn_seat)
            {
                timeline.push((at, turn_seat));
            }
        }
    }
    Ok(CropHint {
        side,
        seat,
        timeline,
    })
}

/// Convert a finite wall-clock float to exact seconds at the speaker clock's
/// millisecond precision; the crop planner aligns keys to frames later.
fn seconds_from_f64(value: f64) -> Seconds {
    Seconds::new((value * 1000.0).round() as i64, 1000)
}

/// The candidate asset's show seat for `side`.
fn candidate_seat(
    project: &Project,
    candidate: &Candidate,
    frames: &FrameSet,
    options: &SelectOptions,
    side: Side,
    show: Option<&Subjects>,
) -> Option<f64> {
    if !matches!(side, Side::Left | Side::Right) {
        return None;
    }
    let derived;
    let subjects = match show {
        Some(show) => show,
        None => {
            derived = subjects_from_frames(frames, options.face_cam, options.work_cams);
            &derived
        }
    };
    let origin = crate::angles::session_part(project, candidate).map(|(origin, _)| origin);
    let cams = crate::judge::camera_assets(project, origin, candidate, false);
    let cam = cams
        .iter()
        .find_map(|(cam, asset)| (*asset == candidate.asset).then_some(*cam))?;
    match subjects.seats.get(&cam)? {
        Seats::Single { single } => Some(*single),
        Seats::Pair { left, right } => match side {
            Side::Left => Some(*left),
            Side::Right => Some(*right),
            _ => None,
        },
    }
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
pub use crate::plan_build::{
    build_plan, build_plan_aspect, build_plan_with_angles, build_plan_with_angles_aspect,
    build_plan_with_crop, propose,
};

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plan_audio_tests.rs"]
mod audio_tests;

#[cfg(test)]
#[path = "plan_speaker_tests.rs"]
mod speaker_tests;

#[cfg(test)]
#[path = "plan_audit_tests.rs"]
mod audit_tests;
