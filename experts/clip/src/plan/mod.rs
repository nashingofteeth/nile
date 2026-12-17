//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

pub(crate) mod angles;
pub(crate) mod crop;
pub(crate) mod crop_adjust;
pub(crate) mod crop_notes;
pub(crate) mod crop_path;
pub(crate) mod crop_plan;
pub(crate) mod pins;
pub(crate) mod pins_apply;
pub(crate) mod pins_remove;
pub(crate) mod plan_build;
pub(crate) mod reframe;
pub(crate) mod speaker_crop;
pub(crate) mod speakers;
pub(crate) mod subjects;

use std::collections::BTreeMap;

use nle_core::{
    Action, Intent, IntentExpectation, IntentScope, IntentSequence, Project, Seconds, secs_f64,
};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use self::angles::{AngleSpan, plan_angles};
use self::crop_plan::{CropProvenance, crop_provenance, plan_crop_keys};
use self::pins_apply::apply as apply_corrections;
use crate::candidate::{Candidate, SelectOptions, select_candidate};
use crate::error::Error;
use crate::frames::{FrameSet, read_frames};
use crate::judge::{plan_judged_angles_full, read_judge_reply};
use crate::judge_live::{judge_cameras, judge_prompt, run_live_judge};
#[cfg(test)]
use crate::source::candidate_from_selection;
use crate::source::{candidate_from_selection_at, read_selection};
use crate::visual::{PerCam, read_per_cam};

/// The opaque payload schema carried by an intent.
pub const PLAN_SCHEMA: &str = "clip.plan/8";

/// Which deliverable a plan renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Aspect {
    /// The source sequence's aspect. A span whose picture differs (4:3 into
    /// 16:9, or a vertical camera in a landscape show) is reframed with a
    /// canvas-space target-aspect crop and fit-aware placement.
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

pub(crate) use self::speaker_crop::{
    apply_pin_crop_sides, crop_side_and_turns, frames_have_signal, planned_speaker_crop,
};

/// One camera pin in a decision file, in source seconds.
#[derive(Debug, Clone, Copy, serde::Deserialize)]
struct CameraWindow {
    from: f64,
    to: f64,
    cam: u32,
}

#[derive(Debug, Default, serde::Deserialize)]
struct CameraDecisions {
    #[serde(default)]
    windows: Vec<CameraWindow>,
}

/// Camera number to (asset id, file name) for the project's video parts.
fn camera_assets_by_number(project: &Project) -> BTreeMap<u32, (u32, String)> {
    let mut cams = BTreeMap::new();
    for media in &project.media {
        let Some(name) = media.path.file_name().and_then(|name| name.to_str()) else {
            continue;
        };
        if !name.to_ascii_lowercase().ends_with(".mp4") {
            continue;
        }
        if let Some(cam) = crate::candidate::camera_number(name) {
            cams.insert(cam, (media.id, name.to_string()));
        }
    }
    cams
}

/// Pin a camera for every span that mostly sits inside a decision window.
///
/// A span is changed only when more than half of it overlaps the window, so a
/// narrow decision does not swallow a neighbouring beat.
fn apply_camera_windows(
    mut angles: Vec<crate::angles::AngleSpan>,
    windows: &[CameraWindow],
    cams: &BTreeMap<u32, (u32, String)>,
) -> Vec<crate::angles::AngleSpan> {
    for span in &mut angles {
        let start = nle_core::secs_f64(&span.start);
        let end = nle_core::secs_f64(&span.end);
        let length = end - start;
        if length <= 0.0 {
            continue;
        }
        let mut best: Option<(f64, CameraWindow)> = None;
        for window in windows {
            let overlap = (end.min(window.to) - start.max(window.from)).max(0.0);
            if overlap > length / 2.0 && best.is_none_or(|(seen, _)| overlap > seen) {
                best = Some((overlap, *window));
            }
        }
        if let Some((_, window)) = best
            && let Some((asset, name)) = cams.get(&window.cam)
        {
            span.asset = *asset;
            span.asset_name = name.clone();
        }
    }
    angles
}

fn apply_camera_decisions(
    project: &Project,
    angles: Vec<crate::angles::AngleSpan>,
    path: Option<&std::path::Path>,
) -> Result<Vec<crate::angles::AngleSpan>, Error> {
    let Some(path) = path else {
        return Ok(angles);
    };
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let decisions: CameraDecisions =
        serde_json::from_slice(&bytes).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        })?;
    Ok(apply_camera_windows(
        angles,
        &decisions.windows,
        &camera_assets_by_number(project),
    ))
}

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
        Some(selection) => candidate_from_selection_at(
            &selection,
            &project,
            context.project_root(),
            &transcripts,
            options.selection_index,
        )?,
        None => select_candidate(&project, &transcripts, options)?,
    };
    if let Some(corrections) = &options.corrections {
        crate::pins::adjust_candidate(&project, &mut candidate, corrections);
    }
    let active = (!project.sequences.is_empty()).then(|| project.active_id());
    // Separate legacy windowless nudges (whole candidate) from notes tied to
    // one containing shot.  Windowed notes are overlaid after crop keys are
    // built so reshaping one shot never moves its neighbours.
    let adjustments: Vec<crate::pins::CropAdjust> = options
        .corrections
        .as_ref()
        .map(|corrections| {
            corrections
                .crop_adjusts_for(&project, active, None)
                .into_iter()
                .cloned()
                .collect()
        })
        .unwrap_or_default();
    let mut global_scale = 1.0;
    let mut global_shift = 0.0;
    let mut has_global = false;
    for adjust in &adjustments {
        if adjust.start.is_none()
            && adjust.end.is_none()
            && adjust.asset.is_none_or(|asset| asset == candidate.asset)
        {
            global_scale *= adjust.scale;
            global_shift += adjust.shift_x;
            has_global = true;
        }
    }
    let crop = has_global.then_some((global_scale, global_shift));
    let localized: Vec<crate::pins::CropAdjust> = adjustments
        .into_iter()
        .filter(|adjust| adjust.start.is_some() || adjust.end.is_some())
        .collect();
    let anchors = options
        .corrections
        .as_ref()
        .map(|corrections| corrections.crop_anchors_for(active, candidate.asset))
        .unwrap_or_default();
    let mut hint = planned_speaker_crop(&project, &candidate, options)?;
    if let Some(corrections) = &options.corrections {
        apply_pin_crop_sides(&project, &mut hint, &candidate, corrections, active);
    }
    let spliced = !candidate.moments.is_empty();
    let angles = if spliced {
        if options.angles {
            if options.judge.is_some() && options.moment_judges.is_empty() {
                return Err(Error::Invalid(
                    "a composite needs one --judge-sheet per moment; pass one sheet per moment or omit it to follow the program cuts".into(),
                ));
            }
            let judged = planned_angles(&project, &candidate, options)?;
            if judged.is_empty() {
                crate::angles::program_angles(&project, &candidate)
            } else {
                judged
            }
        } else {
            Vec::new()
        }
    } else {
        planned_angles(&project, &candidate, options)?
    };
    let angles = apply_camera_decisions(&project, angles, options.camera_decisions.as_deref())?;
    let motion_frames = if options.crop_motion && options.frames.is_some() {
        options
            .frames
            .as_ref()
            .map(|path| read_frames(path))
            .transpose()?
            .unwrap_or_default()
    } else {
        FrameSet::new()
    };
    let (source_width, source_height) = project
        .media
        .iter()
        .find(|asset| asset.id == candidate.asset)
        .and_then(|asset| asset.video_size())
        .ok_or(Error::NoVideoAsset {
            asset: candidate.asset,
        })?;
    // Motion keys are authored per pasted span, so an angle cut keeps the
    // close-up panning while the wide host shot stays centred. A manual crop
    // or a subject-box product still takes precedence over motion.
    let speaker_side = hint.side;
    let speaker_segments = hint.segments.clone();
    // The overhead work camera sees both workers; lock it to the hand-motion
    // side across the candidate so the crop does not flip between them. Only
    // the overhead camera contributes: the close-up's left/right clusters are
    // fingers, not seats.
    let work_side = {
        let start = secs_f64(&candidate.start);
        let end = secs_f64(&candidate.end);
        let (mut left, mut right) = (0.0, 0.0);
        for row in motion_frames
            .get(&options.work_cams[0])
            .into_iter()
            .flatten()
        {
            let Some(t) = row.t else { continue };
            if t < start || t > end {
                continue;
            }
            let (Some(left_x), Some(right_x), Some(motion_x)) = (
                row.material_left.as_ref().and_then(|point| point.x),
                row.material_right.as_ref().and_then(|point| point.x),
                row.motion.as_ref().and_then(|point| point.x),
            ) else {
                continue;
            };
            let weight = row
                .motion
                .as_ref()
                .and_then(|point| point.frac)
                .unwrap_or(0.0);
            if (left_x - motion_x).abs() <= (right_x - motion_x).abs() {
                left += weight;
            } else {
                right += weight;
            }
        }
        if right > left * 1.05 {
            Some(crate::speakers::Side::Right)
        } else if left > right * 1.05 {
            Some(crate::speakers::Side::Left)
        } else {
            None
        }
    };
    // One frame on the delivery grid makes a speaker change a straight cut
    // instead of a visible slide.
    let frame = project
        .media
        .iter()
        .find(|asset| asset.id == candidate.asset)
        .and_then(|asset| crate::candidate::timeline_fps(&project, asset))
        .map(|fps| Seconds::from_integer(1) / fps)
        .unwrap_or(Seconds::new(1, 25));
    let motion = options.crop_motion && options.crop_analysis.is_none() && crop.is_none();
    let keys = if !motion && !spliced {
        let keys = plan_crop_keys(
            context,
            options.crop_analysis.as_ref(),
            &candidate,
            &project,
            crop,
            &anchors,
            hint,
        )?;
        // The face camera never pans, whichever signal produced the keys.
        let mut keys = if candidate.camera_number() == Some(options.face_cam) {
            crate::crop_plan::hard_cut_keys(keys, frame)
        } else {
            keys
        };
        if !localized.is_empty() && !spliced {
            crop_adjust::apply_crop_adjusts(
                &mut keys,
                &localized,
                candidate.asset,
                candidate.start,
                candidate.end,
                source_width,
                source_height,
                frame,
            );
        }
        keys
    } else {
        Vec::new()
    };
    let span_keys: Vec<Vec<nle_core::timeline::CropKey>> = if motion {
        let spans: Vec<crate::angles::AngleSpan> = if angles.is_empty() {
            candidate
                .spans()
                .map(|(start, end)| crate::angles::AngleSpan {
                    asset: candidate.asset,
                    asset_name: candidate.asset_name.clone(),
                    start,
                    end,
                })
                .collect()
        } else {
            angles.clone()
        };
        spans
            .iter()
            .map(
                |span| match crate::candidate::camera_number(&span.asset_name) {
                    Some(cam)
                        if options.work_cams.contains(&cam)
                            || Some(cam) == candidate.camera_number()
                            || cam == options.face_cam =>
                    {
                        // Only the face camera cares about the speaker's
                        // side; work cameras follow the moving hands. The
                        // face camera holds a seat per turn and cuts; the
                        // work cameras follow, damped against gestures.
                        let (side_hint, turn_segments) = crop_side_and_turns(
                            cam,
                            options.face_cam,
                            speaker_side,
                            work_side,
                            &speaker_segments,
                        );
                        let mut keys = if cam == options.face_cam {
                            crate::crop_plan::face_keys_for(
                                &motion_frames,
                                Some(cam),
                                side_hint,
                                turn_segments,
                                span.start,
                                span.end,
                                source_width,
                                source_height,
                                frame,
                            )
                        } else {
                            crate::crop_plan::motion_keys_for(
                                &motion_frames,
                                Some(cam),
                                side_hint,
                                turn_segments,
                                options.crop_target,
                                span.start,
                                span.end,
                                source_width,
                                source_height,
                            )
                        };
                        if !localized.is_empty() {
                            crop_adjust::apply_crop_adjusts(
                                &mut keys,
                                &localized,
                                span.asset,
                                span.start,
                                span.end,
                                source_width,
                                source_height,
                                frame,
                            );
                        }
                        keys
                    }
                    _ => Vec::new(),
                },
            )
            .collect()
    } else {
        Vec::new()
    };
    let landscape = crate::plan_build::build_plan_with_span_keys_aspect(
        &project,
        candidate.clone(),
        angles.clone(),
        Vec::new(),
        &span_keys,
        Aspect::Landscape,
    )?;
    let mut portrait = crate::plan_build::build_plan_with_span_keys_aspect(
        &project,
        candidate,
        angles,
        keys,
        &span_keys,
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

/// Diarized speech intervals mapped onto the candidate asset's source clock.
fn active_speech(
    project: &Project,
    candidate: &Candidate,
    path: Option<&std::path::Path>,
) -> Result<Vec<(Seconds, Seconds)>, Error> {
    let Some(path) = path else {
        return Ok(Vec::new());
    };
    let turns = crate::speakers::read_turns(path)?;
    let offset = crate::angles::show_offset(project, candidate.asset)
        .map(|value| secs_f64(&value))
        .unwrap_or(0.0);
    let start_bound = secs_f64(&candidate.start);
    let end_bound = secs_f64(&candidate.end);
    let mut windows = Vec::new();
    for turn in turns {
        let start = turn.start - offset;
        let end = turn.end - offset;
        if end > start && end > start_bound && start < end_bound {
            let to_seconds =
                |value: f64| Seconds::new((value.max(0.0) * 1_000_000.0).round() as i64, 1_000_000);
            windows.push((to_seconds(start), to_seconds(end)));
        }
    }
    Ok(windows)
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
    // Composite candidates judge each moment against its own sheet; with no
    // per-moment judges the planner falls back to the imported program cuts.
    if candidate.moments.len() > 1 {
        if options.moment_judges.is_empty() {
            return Ok(Vec::new());
        }
        if options.moment_judges.len() != candidate.moments.len() {
            return Err(Error::Invalid(format!(
                "a composite needs one --judge-sheet per moment ({}), got {}; omit --judge-sheet to follow the program cuts",
                candidate.moments.len(),
                options.moment_judges.len()
            )));
        }
        let mut out = Vec::new();
        for (index, moment) in candidate.moments.iter().enumerate() {
            let mut span_candidate = candidate.clone();
            span_candidate.moments.clear();
            span_candidate.start = moment.start;
            span_candidate.end = moment.end;
            span_candidate.words = candidate
                .words
                .iter()
                .filter(|word| word.end > moment.start && word.start < moment.end)
                .cloned()
                .collect();
            let mut span_options = options.clone();
            span_options.moment_judges.clear();
            span_options.judge = Some(options.moment_judges[index].clone());
            let judged = planned_angles(project, &span_candidate, &span_options)?;
            if judged.is_empty() {
                // One unjudgeable moment falls back to the programme for the
                // whole composite rather than shipping a half-cut clip.
                return Ok(Vec::new());
            }
            out.extend(judged);
        }
        return Ok(out);
    }
    let per_cam = match &options.per_cam {
        Some(path) => read_per_cam(path)?,
        None => PerCam::new(),
    };
    let frames = match &options.frames {
        Some(path) => read_frames(path)?,
        None => FrameSet::new(),
    };
    // Sparse `clipgen cv` rows can carry luma/activity but no work boxes,
    // faces or luma3. Feeding those to the backstops would read "no data" as
    // "empty shot" and re-angle every work span to the face camera, merging a
    // judged multicam plan into one shot. Only run the backstops when the
    // rows actually carry a signal they consume.
    let frames = if frames_have_signal(&frames) {
        frames
    } else {
        FrameSet::new()
    };
    let speech = active_speech(project, candidate, options.turns.as_deref())?;
    let mut variants: Vec<Vec<AngleSpan>> = Vec::new();
    if let Some(path) = &options.angle_fixture {
        // Fixtures carry source-time spans, exactly like a plan payload.
        let reply = read_judge_reply(path)?;
        let spans = plan_judged_angles_full(
            project,
            candidate,
            &reply,
            &per_cam,
            options.work_cams,
            &frames,
            options.face_cam,
            &options.judge_cams,
            options.split_overhead,
            options.material_view,
            &speech,
        );
        if !spans.is_empty() {
            variants.push(spans);
        }
    } else if let Some(judge) = &options.judge {
        // No scored/covering camera means no row to judge; run the
        // deterministic plan instead of asking the model about an empty sheet.
        if !judge_cameras(project, candidate, &per_cam, &options.judge_cams).is_empty() {
            let prompt = judge_prompt(
                project,
                candidate,
                &per_cam,
                &frames,
                options.face_cam,
                options.work_cams,
                &options.directives,
                &options.judge_cams,
                options.judge_columns,
            );
            for _ in 0..options.judge_samples.max(1) {
                // The live prompt describes the sheet and speech from clip
                // start, so its spans are clip-relative.
                let mut reply = run_live_judge(judge, &prompt)?;
                crate::judge::shift_relative_spans(&mut reply, candidate.start);
                let spans = plan_judged_angles_full(
                    project,
                    candidate,
                    &reply,
                    &per_cam,
                    options.work_cams,
                    &frames,
                    options.face_cam,
                    &options.judge_cams,
                    options.split_overhead,
                    options.material_view,
                    &speech,
                );
                if !spans.is_empty() {
                    variants.push(spans);
                }
            }
        }
    }
    let judged = if variants.is_empty() {
        Vec::new()
    } else if variants.len() == 1 {
        variants.remove(0)
    } else {
        // Repeated judge calls differ; take the medoid plan by camera-time
        // agreement instead of the first or a best-of-N outlier.
        let index = crate::judge::medoid_index(&variants);
        variants.swap_remove(index)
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
        &[],
        true,
        false,
        &[],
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
        &[],
        true,
        false,
        &[],
    )
}

/// Read the expert's selection, treating an absent file as "no selection".
pub use self::plan_build::{
    build_plan, build_plan_aspect, build_plan_with_angles, build_plan_with_angles_aspect,
    build_plan_with_crop, draft_for_plans, propose,
};

#[cfg(test)]
#[path = "plan_tests.rs"]
mod tests;

#[cfg(test)]
#[path = "plan_more_tests.rs"]
mod more_tests;

#[cfg(test)]
#[path = "plan_audio_tests.rs"]
mod audio_tests;

#[cfg(test)]
#[path = "plan_speaker_tests.rs"]
mod speaker_tests;

#[cfg(test)]
#[path = "plan_audit_tests.rs"]
mod audit_tests;

#[cfg(test)]
#[path = "plan_anchor_tests.rs"]
mod anchor_tests;
