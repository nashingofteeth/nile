//! Compile camera spans and crop keys into a reviewable 9:16 plan.
//!
//! Every edit is a catalog `Action`; the plan is data. Every span starts with
//! its canvas-space `Crop` window; fit-aware `Offset`/`Scale` placement follows
//! it when the sequence fit needs the window centered or resized to fill the
//! output viewport.

use nle_core::timeline::{Segment, Track};
use nle_core::{
    Action, Anchor, AudioSource, CanvasPreset, Clip, ClipPoint, Expectation, ExportPreset, Fit,
    IntentExpectation, IntentRange, IntentScope, IntentSequence, Project, Seconds, TrackKind,
    VideoSettings, frame_of, frame_to_seconds_nearest, secs_f64,
};

use crate::candidate::SelectOptions;
use crate::candidate::{Candidate, CandidateSource, timeline_fps};
use crate::crop_plan::crop_effect_for;
use crate::error::Error;
use crate::plan::{
    Aspect, ClipPlan, PLAN_SCHEMA, PlanPair, PlannedAudio, PlannedAudioPart, ProposalPair, plan,
};
use crate::preflight::preflight;
use nle_expert_kit::ExpertContext;

/// Build a 9:16 clip plan from an already-selected candidate.
///
/// The base video track is the master sequence, so deleting its segments
/// also removes the same span from every other track; pasting the candidate
/// leaves a short, self-contained deliverable.
pub fn build_plan(project: &Project, candidate: Candidate) -> Result<ClipPlan, Error> {
    build_plan_with_crop(project, candidate, Vec::new())
}

/// Build a source-aspect or 9:16 plan.
pub fn build_plan_aspect(
    project: &Project,
    candidate: Candidate,
    aspect: Aspect,
) -> Result<ClipPlan, Error> {
    build_plan_with_angles_aspect(project, candidate, Vec::new(), Vec::new(), aspect)
}

/// Build a plan with an optional keyed crop.
pub fn build_plan_with_crop(
    project: &Project,
    candidate: Candidate,
    crop_keys: Vec<nle_core::timeline::CropKey>,
) -> Result<ClipPlan, Error> {
    build_plan_with_angles(project, candidate, Vec::new(), crop_keys)
}

/// Build a plan with optional camera spans and a keyed first angle.
pub fn build_plan_with_angles(
    project: &Project,
    candidate: Candidate,
    angles: Vec<crate::angles::AngleSpan>,
    crop_keys: Vec<nle_core::timeline::CropKey>,
) -> Result<ClipPlan, Error> {
    build_plan_with_angles_aspect(project, candidate, angles, crop_keys, Aspect::Portrait)
}

/// Build a plan for one aspect with optional camera spans and a keyed first
/// angle. The portrait plan adds the 9:16 crop; the landscape plan adds a
/// target-aspect crop only when the source's picture differs from the source
/// sequence's aspect (the vertical reframe).
pub fn build_plan_with_angles_aspect(
    project: &Project,
    candidate: Candidate,
    angles: Vec<crate::angles::AngleSpan>,
    crop_keys: Vec<nle_core::timeline::CropKey>,
    aspect: Aspect,
) -> Result<ClipPlan, Error> {
    build_plan_with_span_keys_aspect(project, candidate, angles, crop_keys, &[], aspect)
}

/// Build a plan where every pasted span can carry its own crop keys.
///
/// `span_keys[i]` is authored against span `i` (0 = the span's first frame);
/// an empty entry falls back to the single `crop_keys` on the candidate's
/// first span. This is how a composite keeps a per-moment motion pan while a
/// judged angle cut keeps its own framing.
pub fn build_plan_with_span_keys_aspect(
    project: &Project,
    candidate: Candidate,
    angles: Vec<crate::angles::AngleSpan>,
    crop_keys: Vec<nle_core::timeline::CropKey>,
    span_keys: &[Vec<nle_core::timeline::CropKey>],
    aspect: Aspect,
) -> Result<ClipPlan, Error> {
    preflight(project)?;
    let asset = project
        .media
        .iter()
        .find(|asset| asset.id == candidate.asset)
        .ok_or_else(|| Error::MissingAsset(candidate.asset_name.clone()))?;
    let (width, height) = asset.video_size().ok_or(Error::NoVideoAsset {
        asset: candidate.asset,
    })?;
    // A direct `build_plan` call can carry a hand-built candidate; the same
    // whole-frame rule `rank_candidates` applies must hold here, or the paste
    // floors to zero frames and the delete removes the wrong material. The
    // paste lands on the *target* sequence's grid — a derive inherits the
    // source sequence's rate — so guard on that, not on the asset's rate.
    if let Some(fps) = timeline_fps(project, asset)
        && !candidate.spans_a_frame(fps)
    {
        return Err(Error::ShortCandidate);
    }
    let source_sequence = if project.sequences.is_empty() {
        None
    } else {
        Some(project.active_id())
    };
    let source =
        source_sequence.and_then(|id| project.sequences.iter().find(|sequence| sequence.id == id));
    // The landscape plan keeps the source sequence's output aspect, so a
    // vertical camera in a landscape show needs a height window. `None` when
    // the sequence has no size yet: the create path uses the asset's own
    // aspect, which needs no reframe.
    let landscape_target = if aspect == Aspect::Landscape {
        source
            .and_then(|sequence| sequence.video.as_ref())
            .filter(|video| video.height > 0)
            .map(|video| f64::from(video.width) / f64::from(video.height))
    } else {
        None
    };
    let output_aspect = if aspect == Aspect::Portrait {
        let size = CanvasPreset::Portrait9x16.size();
        f64::from(size.width) / f64::from(size.height)
    } else {
        landscape_target.unwrap_or_else(|| f64::from(width) / f64::from(height))
    };
    let inherited_fit = source.map(|sequence| sequence.fit).unwrap_or(Fit::Stretch);
    let mut actions = Vec::new();
    let (track, existing, base_end) = match source.and_then(|sequence| {
        sequence
            .timeline
            .tracks
            .iter()
            .enumerate()
            .find(|(_, track)| track.kind == TrackKind::Video)
    }) {
        Some((index, track)) => (index, track.segments.len(), track.end()),
        None => {
            actions.push(Action::TrackAdd {
                kind: TrackKind::Video,
            });
            (
                source.map_or(0, |sequence| sequence.timeline.tracks.len()),
                0,
                Seconds::from_integer(0),
            )
        }
    };
    // Paste first so the fresh id is the project's current next id; the
    // delete then removes the old material now sitting after it. Predicting
    // the id after a delete would depend on the engine's id cursor, while the
    // expectation anchor needs the real pasted id.
    // `next_clip_id` reads the active sequence; a project with no sequences
    // has no stored ids at all, so the new track starts at one.
    let spliced = !candidate.moments.is_empty();
    let spans: Vec<crate::angles::AngleSpan> = if !angles.is_empty() {
        angles.clone()
    } else if spliced {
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
        vec![crate::angles::AngleSpan {
            asset: candidate.asset,
            asset_name: candidate.asset_name.clone(),
            start: candidate.start,
            end: candidate.end,
        }]
    };
    let needs_reframe = aspect == Aspect::Landscape
        && landscape_target.is_some_and(|target| {
            spans.iter().any(|span| {
                let (sw, sh) = project
                    .media
                    .iter()
                    .find(|media| media.id == span.asset)
                    .and_then(|media| media.video_size())
                    .unwrap_or((width, height));
                !crate::crop::CropWindow::for_aspect(sw, sh, target).is_full()
            })
        });
    // `contain` pads the whole source canvas into the output; a different
    // source aspect can never fill the frame through it, so a landscape
    // reframe overrides that inherited fit to `cover`. Stretch also falls back
    // to cover when the source aspect is so extreme that the crop window needs
    // a scale above the model's 1000% cap (cover does the large scaling itself
    // and only needs the viewport headroom).
    let stretch_overflow = needs_reframe
        && inherited_fit == Fit::Stretch
        && landscape_target.is_some_and(|target| {
            spans.iter().any(|span| {
                let (sw, sh) = project
                    .media
                    .iter()
                    .find(|media| media.id == span.asset)
                    .and_then(|media| media.video_size())
                    .unwrap_or((width, height));
                let base = crate::crop::CropWindow::for_aspect(sw, sh, target);
                if base.is_full() {
                    return false;
                }
                let headroom = 2.0 * crate::reframe::COVER_HEADROOM;
                let wx = (f64::from(sw) + headroom) * 100.0 / (f64::from(sw) * base.w / 100.0);
                let hx = (f64::from(sh) + headroom) * 100.0 / (f64::from(sh) * base.h / 100.0);
                wx > 1000.0 || hx > 1000.0
            })
        });
    let landscape_cover = needs_reframe && (inherited_fit == Fit::Contain || stretch_overflow);
    let effective_fit = match aspect {
        Aspect::Portrait => Fit::Cover,
        Aspect::Landscape if landscape_cover => Fit::Cover,
        Aspect::Landscape => inherited_fit,
    };
    let plan_fit = match aspect {
        Aspect::Portrait => Some(Fit::Cover),
        Aspect::Landscape if landscape_cover => Some(Fit::Cover),
        Aspect::Landscape => None,
    };
    let multi = spans.len() > 1;
    let clip_id = if multi {
        // The program delete runs first, including the sync ripple on other
        // tracks; simulate that batch so the ids are the ones apply will use.
        next_id_after_delete(project, track, existing)?
    } else if project.sequences.is_empty() {
        1
    } else {
        project.next_clip_id()?
    };
    if multi && existing > 0 {
        // Clear the program first: an off-grid paste into the old material
        // splits it and allocates an id the plan did not predict.
        actions.push(Action::DeleteRange {
            track,
            start: 0,
            end: existing - 1,
            ripple: true,
        });
    }
    let mut at = Seconds::from_integer(0);
    for span in &spans {
        actions.push(Action::Paste {
            track,
            at: secs_f64(&at),
            ripple: true,
            // The project assigns fresh ids; `clip_id` above predicts the
            // first one, which is what the expectations anchor to.
            segment: Some(Segment::Clip(Clip::new(
                0, span.asset, span.start, span.end,
            ))),
        });
        at += span.end - span.start;
    }
    if !multi && existing > 0 {
        actions.push(Action::DeleteRange {
            track,
            start: 1,
            end: existing,
            ripple: true,
        });
    }
    for (index, span) in spans.iter().enumerate() {
        let id = clip_id
            .checked_add(
                u32::try_from(index)
                    .map_err(|_| Error::Invalid("clip id space exhausted".into()))?,
            )
            .ok_or_else(|| Error::Invalid("clip id space exhausted".into()))?;
        let (span_w, span_h) = project
            .media
            .iter()
            .find(|media| media.id == span.asset)
            .and_then(|media| media.video_size())
            .unwrap_or((width, height));
        let first = index == 0 && span.asset == candidate.asset;
        let mut keys = span_keys.get(index).cloned().unwrap_or_default();
        let from_single = keys.is_empty() && first;
        if from_single {
            keys = crop_keys.clone();
        }
        if from_single {
            // The span may start a fraction of a frame away from the mined
            // window; shift the authored keys onto the span and clamp the head.
            let shift = candidate.start - span.start;
            let mut last = None;
            keys = keys
                .into_iter()
                .filter_map(|mut key| {
                    key.at += shift;
                    if key.at < Seconds::from_integer(0) {
                        key.at = Seconds::from_integer(0);
                    }
                    if last == Some(key.at) {
                        return None;
                    }
                    last = Some(key.at);
                    Some(key)
                })
                .collect();
        }
        let fps = timeline_fps(project, asset);
        let stack = if aspect == Aspect::Portrait {
            let crop = crop_effect_for(span_w, span_h, keys, fps)?;
            crate::reframe::stack_for_crop(span_w, span_h, output_aspect, Fit::Cover, crop, fps)?
        } else if let Some(target) = landscape_target
            && let Some(crop) = crate::crop_plan::reframe_effect(span_w, span_h, target)
        {
            crate::reframe::stack_for_crop(span_w, span_h, output_aspect, effective_fit, crop, fps)?
        } else {
            Vec::new()
        };
        for effect in stack {
            actions.push(Action::AddEffect {
                track,
                clip: id,
                effect,
                index: None,
            });
        }
    }

    let label = truncate(&candidate.label(), 48);
    let name = format!("clip: {label}");
    let mut sequence_plan = match source_sequence {
        Some(from) => IntentSequence::Derive {
            from,
            name,
            video: None,
            canvas: (aspect == Aspect::Portrait).then_some(CanvasPreset::Portrait9x16),
            fit: plan_fit,
            fps: None,
            preset: Some(ExportPreset::Preview),
            audio_source: None,
            force: false,
        },
        None => IntentSequence::Create {
            name,
            fps: asset.fps(),
            video: (aspect == Aspect::Landscape)
                .then(|| asset.video_size())
                .flatten()
                .map(|(width, height)| VideoSettings { width, height }),
            canvas: (aspect == Aspect::Portrait).then_some(CanvasPreset::Portrait9x16),
            fit: plan_fit,
            preset: Some(ExportPreset::Preview),
            audio_source: None,
        },
    };
    // The derived sequence copies the source timeline, so the base-video
    // delete cannot be relied on to remove a full-track follower (the sync
    // skips it). Clear every non-base track explicitly, then compose only the
    // candidate's show-clock mic window: a clip is the base picture plus its
    // sound, not the show's overlays or the whole programme audio.
    let (audio, follower_actions) = match source {
        Some(sequence) if source_sequence.is_some() => compose_followers(
            project,
            sequence,
            &candidate,
            &sequence_plan,
            &actions,
            track,
        )?,
        _ => (None, Vec::new()),
    };
    actions.extend(follower_actions);
    if audio.is_some() {
        // The clip has its own mic: keep camera scratch audio out of the mix.
        match &mut sequence_plan {
            IntentSequence::Create { audio_source, .. }
            | IntentSequence::Derive { audio_source, .. } => {
                *audio_source = Some(AudioSource::Tracks);
            }
        }
    }

    let target_sequence = source_sequence.unwrap_or(0);
    let mut ranges: Vec<IntentRange> = spans
        .iter()
        .map(|span| IntentRange::Source {
            asset: span.asset,
            start: span.start,
            end: span.end,
        })
        .collect();
    // The base track is the master sequence: the delete removes its whole
    // original range (the paste at 0 shifts it later, and the sync drops the
    // same span on every other track). The derived sequence has no id yet, so
    // the range names the source sequence it copies.
    if existing > 0
        && base_end > Seconds::from_integer(0)
        && let Some(sequence) = source_sequence
    {
        ranges.push(IntentRange::Timeline {
            sequence,
            start: Seconds::from_integer(0),
            end: base_end,
        });
    }
    let scope = IntentScope { ranges };
    // The pasted span is clamped to whole frames; the anchor must name the
    // clip's applied source range or apply refuses an off-grid selection end.
    let anchor_end = applied_span_end(project, spans[0].asset, spans[0].start, spans[0].end);
    let expectation = IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: clip_id,
                source: spans[0].start,
            },
            end: ClipPoint {
                clip: clip_id,
                source: anchor_end,
            },
        },
        expect: Expectation::Cam {
            asset: Some(spans[0].asset),
            group: None,
            tolerance_frames: 0,
        },
    };
    let title = format!("Pick {label} ({})", aspect.label());
    let method = match candidate.source {
        CandidateSource::Deterministic => "deterministic transcript run, no model call",
        CandidateSource::Selection => "mined selection, model-assisted",
    };
    let cut = if spliced {
        format!(" {} moment(s) spliced.", spans.len())
    } else if angles.is_empty() {
        String::new()
    } else {
        format!(" {} angle cut(s).", angles.len().saturating_sub(1))
    };
    let framing = match aspect {
        Aspect::Landscape => "16:9 source aspect",
        Aspect::Portrait => "9:16 crop",
    };
    let brief = format!(
        "{} — {method}; {framing} and a cam check.{cut}",
        candidate.rationale
    );
    Ok(ClipPlan {
        schema: PLAN_SCHEMA.into(),
        title,
        brief,
        candidate,
        aspect,
        audio,
        crop: None,
        angles,
        source_sequence,
        sequence_plan,
        target_sequence,
        clip_id,
        track,
        scope,
        actions,
        expectation,
    })
}

/// Map the candidate's source window onto the source sequence's timeline.
///
/// The candidate names source time on the video asset; the audio track is in
/// show (timeline) time. One base-video clip must contain the whole window.
/// The base clip's speed is returned because the derive pastes the source
/// span at 1x: the derived duration is the source span, while the mic window
/// is the shorter show span.
fn candidate_timeline(
    sequence: &nle_core::Sequence,
    asset: u32,
    start: Seconds,
    end: Seconds,
) -> Result<(Seconds, Seconds, Seconds), Error> {
    let track = sequence
        .timeline
        .tracks
        .iter()
        .find(|track| track.kind == TrackKind::Video)
        .ok_or(Error::AudioMapping)?;
    for (index, segment) in track.segments.iter().enumerate() {
        let Segment::Clip(clip) = segment else {
            continue;
        };
        if clip.asset != asset || clip.asset_in > start || clip.asset_out < end {
            continue;
        }
        if clip.speed <= Seconds::from_integer(0) {
            return Err(Error::AudioMapping);
        }
        let base = track.start_of(index);
        return Ok((
            base + clip.timeline_offset_of(start),
            base + clip.timeline_offset_of(end),
            clip.speed,
        ));
    }
    Err(Error::AudioMapping)
}

/// A camera recording that shares the show clock with the mic: when the
/// edited base track cuts away from the candidate asset, no single base clip
/// contains the window. If the mic track starts at zero on its own clock, map
/// the candidate through its camera part's `group_start - file_start` offset
/// (zero for part 0) and use that interval on the mic's clock.
fn session_clock_window(
    project: &Project,
    audio_track: &nle_core::Track,
    asset: u32,
    start: Seconds,
    end: Seconds,
) -> Result<(Seconds, Seconds, Seconds), Error> {
    let Some(Segment::Clip(mic)) = audio_track.segments.first() else {
        return Err(Error::AudioMapping);
    };
    if mic.asset_in != Seconds::from_integer(0) || mic.speed != Seconds::from_integer(1) {
        return Err(Error::AudioMapping);
    }
    // One asset is one continuous recording, so every part of it must agree
    // on the show offset; a candidate may sit in an off-air gap and the
    // shared offset still maps its source clock.
    let offset = crate::angles::show_offset(project, asset).ok_or(Error::AudioMapping)?;
    Ok((start + offset, end + offset, Seconds::from_integer(1)))
}

/// Clear every follower track and compose the candidate's mic window.
///
/// A derived clip is self-contained: the base video window plus the chosen
/// audio. The source's overlay tracks would otherwise keep material past the
/// clip (and composite over the crop), so they are cleared with the audio;
/// a separate audio track is then rebuilt from the candidate's show-clock
/// window. A show without an audio track keeps its embedded audio and still
/// drops the overlays.
fn compose_followers(
    project: &Project,
    sequence: &nle_core::Sequence,
    candidate: &Candidate,
    plan: &IntentSequence,
    video_actions: &[Action],
    base_track: usize,
) -> Result<(Option<PlannedAudio>, Vec<Action>), Error> {
    let simulated = simulated_project(project, plan, video_actions)?;
    let lengths: Vec<usize> = simulated
        .timeline
        .tracks
        .iter()
        .map(|track| track.segments.len())
        .collect();
    let mut actions = Vec::new();
    for index in 0..sequence.timeline.tracks.len() {
        if index == base_track {
            continue;
        }
        let len = lengths.get(index).copied().unwrap_or(0);
        if len > 0 {
            actions.push(Action::DeleteRange {
                track: index,
                start: 0,
                end: len - 1,
                ripple: true,
            });
        }
    }
    let audio_tracks: Vec<usize> = sequence
        .timeline
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, track)| {
            track.kind == TrackKind::Audio
                && track
                    .segments
                    .iter()
                    .any(|segment| matches!(segment, Segment::Clip(_)))
        })
        .map(|(index, _)| index)
        .collect();
    let Some(&audio_index) = audio_tracks.first() else {
        // No mic material: the video's embedded audio travels with the clip.
        return Ok((None, actions));
    };
    if audio_tracks.len() > 1 {
        return Err(Error::AudioAmbiguous {
            tracks: audio_tracks.len(),
        });
    }
    let audio_track = &sequence.timeline.tracks[audio_index];
    let fps = simulated.fps.ok_or(Error::NoBaseRate)?;
    let video_end = simulated
        .timeline
        .track(base_track)
        .map_or_else(|| Seconds::from_integer(0), |track| track.end());
    let total_frames = frame_of(Some(&fps), secs_f64(&video_end));
    // Each moment maps to its own show-clock span; the derived audio is the
    // concatenation of those spans, never the envelope between them.
    let windows: Vec<(Seconds, Seconds)> = candidate.spans().collect();
    let mut kept = 0usize;
    let mut previous_frame = 0i64;
    let mut written = Seconds::from_integer(0);
    for (window_index, (window_start, window_end)) in windows.iter().enumerate() {
        let (timeline_start, timeline_end, base_speed) =
            match candidate_timeline(sequence, candidate.asset, *window_start, *window_end) {
                Ok(mapped) => mapped,
                Err(Error::AudioMapping) => session_clock_window(
                    project,
                    audio_track,
                    candidate.asset,
                    *window_start,
                    *window_end,
                )?,
                Err(error) => return Err(error),
            };
        let mut wanted = Vec::new();
        let mut cursor = timeline_start;
        for (index, segment) in audio_track.segments.iter().enumerate() {
            let Segment::Clip(clip) = segment else {
                continue;
            };
            let seg_start = audio_track.start_of(index);
            let seg_end = seg_start + clip.duration();
            if seg_end <= cursor || seg_start >= timeline_end {
                continue;
            }
            let from = seg_start.max(cursor);
            let to = seg_end.min(timeline_end);
            if from > cursor {
                // A gap in the source audio: refuse rather than ship a silent hole.
                return Err(Error::AudioCoverage { track: audio_index });
            }
            wanted.push((clip.clone(), seg_start, from, to));
            cursor = to;
        }
        if wanted.is_empty() || cursor < timeline_end {
            return Err(Error::AudioCoverage { track: audio_index });
        }

        // Round every part boundary cumulatively on the derived grid: the parts
        // then tile the pasted video exactly, so `clamp_to_media` has nothing to
        // re-round and adjacent parts cannot open a one-frame gap.
        let window_len = *window_end - *window_start;
        let last_window = window_index + 1 == windows.len();
        for (part_index, (clip, seg_start, _part_from, part_to)) in wanted.iter().enumerate() {
            let out_end = written + (*part_to - timeline_start) / base_speed;
            let mut end_frame = frame_of(Some(&fps), secs_f64(&out_end));
            if last_window && part_index + 1 == wanted.len() {
                end_frame = total_frames;
            }
            let end_frame = end_frame.clamp(previous_frame, total_frames);
            let frames = end_frame - previous_frame;
            let start = frame_to_seconds_nearest(previous_frame, fps);
            let end = frame_to_seconds_nearest(end_frame, fps);
            if frames <= 0 {
                // A sub-frame sliver has no whole frame to paste; the next part
                // starts where this one would have ended, so no hole is left.
                continue;
            }
            let show_start = timeline_start + (start - written) * base_speed;
            let show_end = timeline_start + (end - written) * base_speed;
            let from = show_start.max(*seg_start);
            let to = show_end.min(*part_to);
            if to <= from {
                continue;
            }
            let source_start = clip.source_at(from - *seg_start);
            let source_end = clip.source_at(to - *seg_start);
            let span = end - start;
            if span <= Seconds::from_integer(0) {
                continue;
            }
            previous_frame = end_frame;
            let speed = (source_end - source_start) / span;
            let mut segment = Clip::new(0, clip.asset, source_start, source_end);
            segment.speed = speed;
            actions.push(Action::Paste {
                track: audio_index,
                at: secs_f64(&start),
                ripple: false,
                segment: Some(Segment::Clip(segment)),
            });
            kept += 1;
        }
        written += window_len;
    }
    if kept == 0 {
        return Err(Error::AudioCoverage { track: audio_index });
    }

    // The engine clamps every pasted clip to whole frames, so the planned
    // source/timeline numbers are not necessarily the applied ones. Replay
    // the whole batch on a derived copy and report the clips it lands; the
    // payload then describes the sequence that will be exported.
    let mut applied_actions = video_actions.to_vec();
    applied_actions.extend(actions.iter().cloned());
    let applied = simulated_project(project, plan, &applied_actions)?;
    let Some(audio_track) = applied.timeline.track(audio_index) else {
        return Err(Error::AudioCoverage { track: audio_index });
    };
    let mut parts = Vec::new();
    for (index, segment) in audio_track.segments.iter().enumerate() {
        let Segment::Clip(clip) = segment else {
            return Err(Error::AudioCoverage { track: audio_index });
        };
        let start = audio_track.start_of(index);
        parts.push(PlannedAudioPart {
            asset: clip.asset,
            asset_name: asset_name(&applied, clip.asset),
            source_start: clip.asset_in,
            source_end: clip.asset_out,
            timeline_start: start,
            timeline_end: start + clip.duration(),
            speed: clip.speed,
        });
    }
    if parts.is_empty() {
        return Err(Error::AudioCoverage { track: audio_index });
    }
    Ok((
        Some(PlannedAudio {
            track: audio_index,
            parts,
        }),
        actions,
    ))
}

/// A pooled asset's file name, for a brief or report.
fn asset_name(project: &Project, id: u32) -> String {
    project
        .media
        .iter()
        .find(|asset| asset.id == id)
        .map(|asset| {
            asset
                .path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| asset.path.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| format!("asset {id}"))
}

/// Replay `actions` on a derived clone and return the resulting project.
///
/// The derive copies the source timeline; the base-video actions then shift,
/// split and trim the followers through the sequence sync. Replaying is the
/// only way to know the applied segment counts and whole-frame-clamped ranges.
fn simulated_project(
    project: &Project,
    plan: &IntentSequence,
    actions: &[Action],
) -> Result<Project, Error> {
    let IntentSequence::Derive {
        from,
        name,
        video,
        canvas,
        fit,
        fps,
        preset,
        ..
    } = plan
    else {
        return Err(Error::Invalid(
            "audio composition needs a derived sequence".into(),
        ));
    };
    let video = canvas.map(|canvas| canvas.size()).or_else(|| video.clone());
    let mut clone = project.clone();
    let id = clone.derive_sequence_with_fit(*from, name.clone(), *fps, video, *preset, *fit)?;
    let mut document = nle_core::Document::new(clone);
    document.select_sequence(id)?;
    let mut register = None;
    for action in actions {
        document.edit(action, 0.0, &mut register)?;
    }
    Ok(document.project().clone())
}

/// The source end the pasted clip actually gets after whole-frame clamping.
/// The expectation anchor must not name a source time the clip no longer
/// contains (an off-grid selection end did exactly that on the first real
/// two-person run). Run the engine's own clamp on the one clip rather than
/// copying it: the media-end floor (rounding up would pass EOF, so it falls
/// back a frame) and the exact frame grid are easy to get subtly wrong.
fn applied_span_end(project: &Project, asset: u32, start: Seconds, end: Seconds) -> Seconds {
    let Some(media) = project.media.iter().find(|media| media.id == asset) else {
        return end;
    };
    let Some(fps) = timeline_fps(project, media) else {
        return end;
    };
    let media = |id: u32| {
        project
            .media
            .iter()
            .find(|media| media.id == id)
            .and_then(|media| media.duration())
    };
    let mut track = Track::new(TrackKind::Video);
    track
        .segments
        .push(Segment::Clip(Clip::new(1, asset, start, end)));
    nle_core::clamp_to_media(&mut track, &media, fps);
    match track.segments.first() {
        Some(Segment::Clip(clip)) => clip.asset_out,
        _ => end,
    }
}

fn next_id_after_delete(project: &Project, track: usize, existing: usize) -> Result<u32, Error> {
    if existing == 0 {
        return Ok(project.next_clip_id()?);
    }
    let mut document = nle_core::Document::new(project.clone());
    let mut register = None;
    document.edit(
        &Action::DeleteRange {
            track,
            start: 0,
            end: existing - 1,
            ripple: true,
        },
        0.0,
        &mut register,
    )?;
    Ok(document.project().next_clip_id()?)
}

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

/// Build the dual-aspect intent draft from a plan pair. Shared by propose and
/// the one-command run loop (which applies directly and refreshes on CAS).
pub fn draft_for_plans(
    context: &ExpertContext,
    plans: &PlanPair,
) -> Result<nle_expert_kit::IntentDraft, Error> {
    let portrait = &plans.portrait;
    let landscape = &plans.landscape;
    let portrait_payload = serde_json::to_value(portrait)
        .map_err(|error| Error::Invalid(format!("serializing the plan payload: {error}")))?;
    let landscape_payload = serde_json::to_value(landscape)
        .map_err(|error| Error::Invalid(format!("serializing the plan payload: {error}")))?;
    let title = format!(
        "Pick {} (9x16 + 16x9)",
        truncate(&portrait.candidate.label(), 40)
    );
    let brief = format!("9:16: {}. 16:9: {}.", portrait.brief, landscape.brief);
    let alternate = nle_core::IntentWork {
        sequence_plan: Some(landscape.sequence_plan.clone()),
        sequence: landscape.target_sequence,
        actions: landscape.actions.clone(),
        expectations: vec![landscape.expectation.clone()],
        scope: landscape.scope.clone(),
        payload: landscape_payload,
    };
    Ok(context
        .draft(portrait.target_sequence, title)
        .brief(brief)
        .scope(portrait.scope.clone())
        .sequence_plan(portrait.sequence_plan.clone())
        .payload(portrait_payload)
        .actions(portrait.actions.clone())
        .expectation(portrait.expectation.clone())
        .alternate(alternate))
}

/// Propose both aspects as one intent. `--propose-only` stops here; normal
/// runs apply the proposal directly.
pub fn propose(
    context: &mut ExpertContext,
    options: &SelectOptions,
) -> Result<ProposalPair, Error> {
    let plans = plan(context, options)?;
    let draft = draft_for_plans(context, &plans)?;
    let intent = context.propose(draft)?;
    Ok(ProposalPair {
        intent,
        landscape: plans.landscape,
        plan: plans.portrait.clone(),
        portrait: plans.portrait,
    })
}
