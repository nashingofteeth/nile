//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

pub(crate) mod angles;
pub(crate) mod crop;
pub(crate) mod crop_plan;
pub(crate) mod pins;
pub(crate) mod pins_apply;
pub(crate) mod pins_remove;
pub(crate) mod plan_build;
pub(crate) mod speakers;
pub(crate) mod subjects;

use std::collections::BTreeMap;

use nle_core::{
    Action, Intent, IntentExpectation, IntentScope, IntentSequence, Project, Seconds, secs_f64,
};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use self::angles::{AngleSpan, plan_angles};
use self::crop_plan::{CropHint, CropProvenance, crop_provenance, plan_crop_keys};
use self::pins_apply::apply as apply_corrections;
use self::speakers::{Side, dominant_side, read_speaker_map, read_turns, speaker_side_map};
use self::subjects::{Seats, Subjects, read_subjects, subjects_from_frames};
use crate::candidate::{Candidate, SelectOptions, select_candidate};
use crate::error::Error;
use crate::frames::{FrameSet, read_frames};
use crate::judge::{plan_judged_angles_full, read_judge_reply};
use crate::judge_live::{judge_cameras, judge_prompt, run_live_judge};
use crate::source::{candidate_from_selection, read_selection};
use crate::visual::{PerCam, read_per_cam};

/// The opaque payload schema carried by an intent.
pub const PLAN_SCHEMA: &str = "clip.plan/8";

/// Which deliverable a plan renders.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Aspect {
    /// The source sequence's aspect. A span whose picture differs (4:3 into
    /// 16:9, or a vertical camera in a landscape show) is reframed with a
    /// keyed target-aspect crop.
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

/// Work cameras follow their own moving hands; only the face camera takes the
/// diarized speaker side and turns. Applying the speaker side to the table
/// view made the overhead crop chase the speaker's seat instead of the work.
fn crop_side_and_turns(
    cam: u32,
    face_cam: u32,
    speaker_side: Option<Side>,
    work_side: Option<Side>,
    speaker_segments: &[(Seconds, Seconds, Side)],
) -> (Option<Side>, &[(Seconds, Seconds, Side)]) {
    if cam == face_cam {
        (speaker_side, speaker_segments)
    } else {
        (work_side, &[])
    }
}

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
        if candidate.camera_number() == Some(options.face_cam) {
            crate::crop_plan::hard_cut_keys(keys, frame)
        } else {
            keys
        }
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
                        if cam == options.face_cam {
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
                        }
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

/// Override the per-turn crop side where a correction pin asks for one
/// (e.g. "put cam 1 shot in this gap cropped to left side person").
fn apply_pin_crop_sides(
    project: &Project,
    hint: &mut CropHint,
    candidate: &Candidate,
    corrections: &crate::pins::Corrections,
    active: Option<u32>,
) {
    let mut pins: Vec<_> = corrections
        .pins
        .iter()
        .filter(|pin| {
            crate::pins::sequence_applies(project, active, pin.sequence)
                && pin
                    .crop_side
                    .is_some_and(|side| matches!(side, Side::Left | Side::Right))
        })
        .collect();
    if pins.is_empty() {
        return;
    }
    pins.sort_by(|left, right| left.start.total_cmp(&right.start));
    for pin in pins {
        let Some(side) = pin.crop_side else {
            continue;
        };
        for (candidate_start, candidate_end) in candidate.spans() {
            let start = secs_f64(&candidate_start).max(pin.start);
            let end = secs_f64(&candidate_end).min(pin.end);
            if end <= start {
                continue;
            }
            let start = seconds_from_f64(start);
            let end = seconds_from_f64(end);
            let mut segments = Vec::with_capacity(hint.segments.len() + 1);
            for (old_start, old_end, old_side) in hint.segments.drain(..) {
                if old_end <= start || old_start >= end {
                    segments.push((old_start, old_end, old_side));
                    continue;
                }
                if old_start < start {
                    segments.push((old_start, start, old_side));
                }
                if old_end > end {
                    segments.push((end, old_end, old_side));
                }
            }
            segments.push((start, end, side));
            segments.sort_by(|left, right| left.0.cmp(&right.0));
            hint.segments = segments;
        }
        if hint.side.is_none() {
            hint.side = Some(side);
        }
    }
}

/// Whether sampled rows carry any signal the visual backstops consume.
fn frames_have_signal(frames: &FrameSet) -> bool {
    frames.values().flatten().any(|frame| {
        frame.vivid.is_some()
            || frame.material.is_some()
            || frame.subject.is_some()
            || frame.luma3.is_some()
            || frame
                .faces
                .iter()
                .any(|face| face.yaw.is_some() || face.mar.is_some())
    })
}

/// The speaker side for the candidate window, the matching show seat, and the
/// per-turn seat timeline.
///
/// All are empty without `--turns`, below the confidence floor, or when the
/// dominant turn is off screen; a seat also needs the candidate's camera to be
/// named in a `CAM n` group. Diarized turns are on the mic/show clock while
/// the candidate window is on the camera file clock, so both are mapped
/// through the asset's shared part offset; parts that disagree leave the crop
/// unsteered rather than pan to the wrong seat.
fn planned_speaker_crop(
    project: &Project,
    candidate: &Candidate,
    options: &SelectOptions,
) -> Result<CropHint, Error> {
    let Some(path) = &options.turns else {
        return Ok(CropHint::default());
    };
    let Some(offset) = crate::angles::show_offset(project, candidate.asset) else {
        return Ok(CropHint::default());
    };
    // Diarized turns are on the mic/show clock; the frames and the candidate
    // are on the camera file clock. Shift the turns once so both the side map
    // (which aligns turn windows with sampled faces) and the pan timeline read
    // the same clock.
    let offset = secs_f64(&offset);
    let mut turns = read_turns(path)?;
    for turn in &mut turns {
        turn.start -= offset;
        turn.end -= offset;
    }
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
    let map = match &options.speakers {
        Some(path) => {
            let mut map = read_speaker_map(path)?;
            for (speaker, side) in &options.speaker_pins {
                if side.is_pin() {
                    map.side_map.insert(speaker.clone(), *side);
                    map.confidence = map.confidence.max(crate::speakers::CONFIDENCE_FLOOR);
                }
            }
            map
        }
        None => speaker_side_map(&turns, &frames, &options.speaker_pins),
    };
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

    // A key is the *destination* of its move, so a key at each turn's start
    // would pan away during that turn. Hold the outgoing seat until a short
    // ramp before the boundary, then arrive on the newcomer's first frame:
    // the window stays on whoever is talking, and a hold key plus a ramp key
    // makes the move end exactly at the turn.
    let max_ramp = Seconds::new(1, 2);
    let min_gap = Seconds::new(1, 24);
    // Diarizers emit sub-100 ms overlaps around the window head/tail; a
    // window that flashes to them is worse than ignoring them.
    let min_overlap = 0.1;
    let mut spans: Vec<(Seconds, Seconds, f64)> = Vec::new();
    let mut side_segments: Vec<(Seconds, Seconds, Side)> = Vec::new();
    if side.is_some() {
        for turn in &turns {
            if !turn.start.is_finite() || !turn.end.is_finite() || turn.end <= turn.start {
                continue;
            }
            let start = turn.start.max(secs_f64(&candidate.start));
            let end = turn.end.min(secs_f64(&candidate.end));
            if end - start < min_overlap {
                continue;
            }
            let Some(turn_side) = map.side_map.get(&turn.speaker).copied() else {
                continue;
            };
            if !matches!(turn_side, Side::Left | Side::Right) {
                continue;
            }
            let Some(turn_seat) = seat_for(turn_side) else {
                continue;
            };
            side_segments.push((seconds_from_f64(start), seconds_from_f64(end), turn_side));
            spans.push((
                seconds_from_f64(start) - candidate.start,
                seconds_from_f64(end) - candidate.start,
                turn_seat,
            ));
        }
    }
    // A turn ends where it ends: a short interjection inside a longer turn
    // must not hold the window after it stops. Evaluate every start and end
    // on the clip clock and take the most recently started still-open turn
    // (the longer one at a shared start). Between turns the previous seat
    // holds.
    let mut events: Vec<Seconds> = vec![Seconds::from_integer(0)];
    for &(start, end, _) in &spans {
        events.push(start);
        events.push(end);
    }
    events.sort();
    events.dedup();
    let mut changes: Vec<(Seconds, f64)> = Vec::new();
    for at in events {
        let active = spans
            .iter()
            .filter(|(start, end, _)| *start <= at && at < *end)
            .max_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.total_cmp(&b.2)));
        let Some(&(_, _, turn_seat)) = active else {
            continue;
        };
        if changes.last().map(|(_, previous)| *previous) != Some(turn_seat) {
            changes.push((at, turn_seat));
        }
    }
    let mut timeline = Vec::new();
    if let Some(&(first_at, first_seat)) = changes.first() {
        // A silent head has no speaker to hold: use the dominant/static seat
        // until the first turn starts instead of pre-rolling a later
        // interjection across the whole gap.
        let head_seat = if first_at > Seconds::from_integer(0) {
            seat.unwrap_or(first_seat)
        } else {
            first_seat
        };
        timeline.push((Seconds::from_integer(0), head_seat));
        let mut current = head_seat;
        let mut previous_at = Seconds::from_integer(0);
        for &(at, turn_seat) in &changes {
            if at <= previous_at {
                continue; // the first change at zero
            }
            if turn_seat == current {
                continue; // the same seat holds through this turn
            }
            let gap = at - previous_at;
            if gap >= min_gap + min_gap {
                let ramp = (gap / Seconds::from_integer(2)).min(max_ramp);
                timeline.push((at - ramp, current));
            }
            timeline.push((at, turn_seat));
            current = turn_seat;
            previous_at = at;
        }
    }
    Ok(CropHint {
        side,
        segments: side_segments,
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
    )
}

/// Read the expert's selection, treating an absent file as "no selection".
pub use self::plan_build::{
    build_plan, build_plan_aspect, build_plan_with_angles, build_plan_with_angles_aspect,
    build_plan_with_crop, propose,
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
