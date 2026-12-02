//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

use nle_core::Expectation;
use nle_core::timeline::Segment;
use nle_core::{
    Action, Anchor, CanvasPreset, Clip, ClipPoint, ExportPreset, Fit, Intent, IntentExpectation,
    IntentRange, IntentScope, IntentSequence, Project, Seconds, TrackKind,
};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::candidate::{Candidate, CandidateSource, SelectOptions, select_candidate, timeline_fps};
use crate::crop_plan::{align_crop_keys, crop_effect, crop_keys_for};
use crate::error::Error;
use crate::source::{candidate_from_selection, read_selection};

/// The opaque payload schema carried by an intent.
pub const PLAN_SCHEMA: &str = "clip.plan/3";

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

/// Provenance for a keyed crop.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropProvenance {
    /// The `a1-...` subject-box product.
    pub analysis: String,
    /// Keys the planner emitted.
    pub keys: usize,
    /// Human-facing summary.
    pub basis: String,
}

/// An intent plus the plan that produced it.
#[derive(Debug, Clone, PartialEq)]
pub struct PlanProposal {
    /// The stored proposal.
    pub intent: Intent,
    /// The exact plan carried in the intent payload.
    pub plan: ClipPlan,
}

/// Refuse `sequence` when it has no frame rate.
///
/// A derive inherits the source sequence's rate, and an in-place intent edits
/// its target's grid, so the sequence an intent addresses must already have a
/// rate or the eventual export fails with the engine's opaque "add a clip
/// first". A video-clip paste or `nile add` fills it; an audio-only insert
/// does not, so a rate-less source is still refused.
pub fn preflight_sequence(project: &Project, sequence: u32) -> Result<(), Error> {
    if project
        .sequence(sequence)
        .is_some_and(|sequence| sequence.fps.is_none())
    {
        return Err(Error::NoBaseRate);
    }
    Ok(())
}

/// Refuse a project whose active sequence has no frame rate.
///
/// `plan` and `propose` derive from the active sequence, so that is the one
/// they must check. `deliver` instead checks the approved intent's own
/// `sequence`: it may name a non-active source sequence.
pub fn preflight(project: &Project) -> Result<(), Error> {
    preflight_sequence(project, project.active_id())
}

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
    let candidate = match selection {
        Some(selection) => {
            candidate_from_selection(&selection, &project, context.project_root(), &transcripts)?
        }
        None => select_candidate(&project, &transcripts, options)?,
    };
    let keys = match options.crop_analysis.as_deref() {
        Some(hash) => crop_keys_for(context, hash, &candidate, &project)?,
        None => Vec::new(),
    };
    let crop_provenance = options.crop_analysis.as_ref().map(|hash| CropProvenance {
        analysis: hash.clone(),
        keys: keys.len(),
        basis: if keys.is_empty() {
            "no usable face; centre crop".into()
        } else {
            format!("{} keyed window(s)", keys.len())
        },
    });
    let mut plan = build_plan_with_crop(&project, candidate, keys)?;
    if let Some(crop) = &crop_provenance {
        plan.brief = format!("{} Crop: {}.", plan.brief, crop.basis);
    }
    plan.crop = crop_provenance;
    Ok(plan)
}

/// Read the expert's selection, treating an absent file as "no selection".
/// Propose the plan through the kit. The expert may propose, never approve.
pub fn propose(
    context: &mut ExpertContext,
    options: &SelectOptions,
) -> Result<PlanProposal, Error> {
    let plan = plan(context, options)?;
    let payload = serde_json::to_value(&plan)
        .map_err(|error| Error::Invalid(format!("serializing the plan payload: {error}")))?;
    let draft = context
        .draft(plan.target_sequence, plan.title.clone())
        .brief(plan.brief.clone())
        .scope(plan.scope.clone())
        .sequence_plan(plan.sequence_plan.clone())
        .payload(payload)
        .actions(plan.actions.clone())
        .expectation(plan.expectation.clone());
    let intent = context.propose(draft)?;
    Ok(PlanProposal { intent, plan })
}

/// Build a 9:16 clip plan from an already-selected candidate.
///
/// The base video track is the master sequence, so deleting its segments
/// also removes the same span from every other track; pasting the candidate
/// leaves a short, self-contained deliverable.
pub fn build_plan(project: &Project, candidate: Candidate) -> Result<ClipPlan, Error> {
    build_plan_with_crop(project, candidate, Vec::new())
}

/// Build a plan with an optional keyed crop.
pub fn build_plan_with_crop(
    project: &Project,
    candidate: Candidate,
    crop_keys: Vec<nle_core::timeline::CropKey>,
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
    let clip_id = if project.sequences.is_empty() {
        1
    } else {
        project.next_clip_id()?
    };
    let clip = Clip::new(clip_id, candidate.asset, candidate.start, candidate.end);
    actions.push(Action::Paste {
        track,
        at: 0.0,
        ripple: true,
        segment: Some(Segment::Clip(clip)),
    });
    if existing > 0 {
        actions.push(Action::DeleteRange {
            track,
            start: 1,
            end: existing,
        });
    }
    let fps = if project.sequences.is_empty() {
        None
    } else {
        project.fps
    };
    let crop_keys = align_crop_keys(crop_keys, fps);
    let crop = crop_effect(width, height, crop_keys);
    if let Some(error) = crop.validation_error() {
        return Err(Error::Invalid(error.to_string()));
    }
    actions.push(Action::AddEffect {
        track,
        clip: clip_id,
        effect: crop,
        index: None,
    });

    let label = truncate(&candidate.label(), 48);
    let name = format!("clip: {label}");
    let sequence_plan = match source_sequence {
        Some(from) => IntentSequence::Derive {
            from,
            name,
            video: None,
            canvas: Some(CanvasPreset::Portrait9x16),
            fit: Some(Fit::Cover),
            fps: None,
            preset: Some(ExportPreset::Preview),
            force: false,
        },
        None => IntentSequence::Create {
            name,
            fps: asset.fps(),
            video: None,
            canvas: Some(CanvasPreset::Portrait9x16),
            fit: Some(Fit::Cover),
            preset: Some(ExportPreset::Preview),
        },
    };
    let target_sequence = source_sequence.unwrap_or(0);
    let mut ranges = vec![IntentRange::Source {
        asset: candidate.asset,
        start: candidate.start,
        end: candidate.end,
    }];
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
    let expectation = IntentExpectation {
        anchor: Anchor::Timeline {
            start: ClipPoint {
                clip: clip_id,
                source: candidate.start,
            },
            end: ClipPoint {
                clip: clip_id,
                source: candidate.end,
            },
        },
        expect: Expectation::Cam {
            asset: Some(candidate.asset),
            group: None,
            tolerance_frames: 0,
        },
    };
    let title = format!("Pick {label}");
    let method = match candidate.source {
        CandidateSource::Deterministic => "deterministic transcript run, no model call",
        CandidateSource::Selection => "mined selection, model-assisted",
    };
    let brief = format!(
        "{} — {method}; 9:16 crop and a cam check.",
        candidate.rationale
    );
    Ok(ClipPlan {
        schema: PLAN_SCHEMA.into(),
        title,
        brief,
        candidate,
        crop: None,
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

fn truncate(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::selection::{SelectedClip, Selection};
    use nle_core::Word;
    use nle_core::analysis::Transcript;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::Effect;
    use nle_core::{Asset, Project};

    /// An empty project with one video track and a base clip pasted into it.
    /// The engine adopts the inserted clip's probed rate.
    fn project_with_pasted_clip() -> Project {
        let mut project = Project::new();
        project.media.push(Asset {
            id: 1,
            path: "cam_a.mp4".into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("6".into()),
                    ..RawFormat::default()
                },
            },
        });
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        let clip = Clip::new(1, 1, Seconds::new(1, 2), Seconds::new(5, 2));
        let mut document = nle_core::Document::new(project);
        let mut register = None;
        document
            .edit(
                &Action::Paste {
                    track: 0,
                    at: 0.0,
                    ripple: true,
                    segment: Some(Segment::Clip(clip)),
                },
                0.0,
                &mut register,
            )
            .expect("paste the base clip");
        document.project().clone()
    }

    fn project_with_video() -> Project {
        project_with_pasted_clip()
    }

    fn project_with_pool_only() -> Project {
        let mut project = Project::new();
        project.media.push(Asset {
            id: 1,
            path: "cam_a.mp4".into(),
            probe: RawProbe {
                streams: vec![RawStream {
                    index: 0,
                    codec_type: Some("video".into()),
                    width: Some(320),
                    height: Some(240),
                    r_frame_rate: Some("30/1".into()),
                    ..RawStream::default()
                }],
                format: RawFormat {
                    duration: Some("6".into()),
                    ..RawFormat::default()
                },
            },
        });
        project
    }

    fn word(text: &str, start: i64, end: i64) -> Word {
        Word {
            text: text.into(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
        }
    }

    fn selected(id: &str, start: i64, end: i64) -> SelectedClip {
        SelectedClip {
            id: id.into(),
            start: Seconds::from_integer(start),
            end: Seconds::from_integer(end),
            quote: "quote".into(),
            reason: "kept".into(),
            moments: Vec::new(),
            score: 1.0,
            approved: false,
        }
    }

    fn selection_with(asset_name: &str, clips: Vec<SelectedClip>) -> Selection {
        Selection {
            schema: crate::selection::SELECTION_SCHEMA.into(),
            prompt: "p".into(),
            prompt_hash: "0".repeat(16),
            asset: 1,
            asset_name: asset_name.into(),
            asset_duration: Some(Seconds::from_integer(6)),
            asset_bytes: None,
            asset_modified_ms: None,
            transcript_hash: "t1-0000000000000000".into(),
            models: crate::selection::Models {
                miner: "fixture".into(),
                reviewer: "off".into(),
            },
            cost: None,
            tokens: None,
            review_note: None,
            review_error: None,
            constraints: crate::selection::Constraints::default(),
            chunks: 1,
            failed_chunks: Vec::new(),
            clips,
        }
    }

    #[test]
    fn a_selection_supplies_the_candidate_and_its_words() {
        let project = project_with_pool_only();
        let transcript = Transcript::new(
            1,
            vec![
                word("before", 0, 1),
                word("inside", 1, 2),
                word("after", 5, 6),
            ],
        );
        let mut selection = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        selection.transcript_hash = transcript.hash();
        let candidate = candidate_from_selection(
            &selection,
            &project,
            std::path::Path::new("."),
            &[transcript],
        )
        .expect("a candidate");
        assert_eq!(candidate.asset, 1);
        assert_eq!(candidate.start, Seconds::from_integer(1));
        assert_eq!(candidate.end, Seconds::from_integer(5));
        assert_eq!(
            candidate
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>(),
            vec!["inside"],
            "only words that overlap the window are kept"
        );
        assert_eq!(candidate.rationale, "kept");
    }

    #[test]
    fn a_composite_or_stale_selection_is_refused_instead_of_truncated() {
        let project = project_with_pool_only();
        let transcript = Transcript::new(1, vec![word("inside", 1, 5)]);
        let mut composite = selected("clip_01", 1, 5);
        composite.moments = vec![
            crate::selection::SelectedMoment {
                start: Seconds::from_integer(1),
                end: Seconds::from_integer(2),
                quote: "a".into(),
            },
            crate::selection::SelectedMoment {
                start: Seconds::from_integer(4),
                end: Seconds::from_integer(5),
                quote: "b".into(),
            },
        ];
        let mut composite_selection = selection_with("cam_a.mp4", vec![composite]);
        composite_selection.transcript_hash = transcript.hash();
        let error = candidate_from_selection(
            &composite_selection,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("a composite needs several edits");
        assert!(matches!(error, Error::NoSelectionCandidate), "{error:?}");

        let stale = selection_with("other.mp4", vec![selected("clip_01", 1, 5)]);
        let error =
            candidate_from_selection(&stale, &project, std::path::Path::new("."), &[transcript])
                .expect_err("a selection copied from another project is stale");
        assert!(matches!(error, Error::StaleSelection { .. }), "{error:?}");
    }

    #[test]
    fn a_review_failure_is_visible_in_the_candidate_rationale() {
        let project = project_with_pool_only();
        let transcript = Transcript::new(1, vec![word("inside", 1, 5)]);
        let mut selection = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        selection.transcript_hash = transcript.hash();
        selection.review_error = Some("model down".into());
        let candidate = candidate_from_selection(
            &selection,
            &project,
            std::path::Path::new("."),
            &[transcript],
        )
        .expect("the unreviewed pool still plans");
        assert!(
            candidate.rationale.contains("review failed: model down"),
            "{}",
            candidate.rationale
        );
    }

    #[test]
    fn a_selection_with_changed_media_or_transcript_is_refused() {
        let project = project_with_pool_only();
        let transcript = Transcript::new(1, vec![word("inside", 1, 5)]);
        let mut changed_media = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        changed_media.transcript_hash = transcript.hash();
        changed_media.asset_duration = Some(Seconds::from_integer(5));
        let error = candidate_from_selection(
            &changed_media,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("a duration change is stale");
        assert!(matches!(error, Error::StaleSelection { .. }), "{error:?}");

        let mut changed_bytes = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        changed_bytes.transcript_hash = transcript.hash();
        changed_bytes.asset_bytes = Some(1);
        let error = candidate_from_selection(
            &changed_bytes,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("a size change is stale");
        assert!(matches!(error, Error::StaleSelection { .. }), "{error:?}");

        let mut changed_mtime = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        changed_mtime.transcript_hash = transcript.hash();
        changed_mtime.asset_modified_ms = Some(1);
        let error = candidate_from_selection(
            &changed_mtime,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("an mtime change is stale");
        assert!(matches!(error, Error::StaleSelection { .. }), "{error:?}");

        let mut changed_transcript = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        changed_transcript.transcript_hash = "t1-0000000000000001".into();
        let error = candidate_from_selection(
            &changed_transcript,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("a different transcript is not the mined one");
        assert!(matches!(error, Error::MissingTranscript), "{error:?}");
    }

    #[test]
    fn a_selection_window_is_clamped_and_a_composite_is_skipped() {
        let project = project_with_pool_only();
        let transcript = Transcript::new(1, vec![word("inside", 1, 5)]);
        let mut selection = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 20)]);
        selection.transcript_hash = transcript.hash();
        let candidate = candidate_from_selection(
            &selection,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect("the window clamps to the asset");
        assert_eq!(candidate.end, Seconds::from_integer(6));

        let mut composite = selected("clip_01", 1, 2);
        composite.moments = vec![
            crate::selection::SelectedMoment {
                start: Seconds::from_integer(1),
                end: Seconds::from_integer(2),
                quote: "a".into(),
            },
            crate::selection::SelectedMoment {
                start: Seconds::from_integer(4),
                end: Seconds::from_integer(5),
                quote: "b".into(),
            },
        ];
        let mut with_single =
            selection_with("cam_a.mp4", vec![composite, selected("clip_02", 1, 5)]);
        with_single.transcript_hash = transcript.hash();
        let candidate = candidate_from_selection(
            &with_single,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect("the single-span clip after the composite is used");
        assert_eq!(candidate.end, Seconds::from_integer(5));
    }

    #[test]
    fn a_selection_without_words_or_past_the_asset_is_refused() {
        let project = project_with_pool_only();

        let words_elsewhere = Transcript::new(1, vec![word("later", 5, 6)]);
        let mut no_words = selection_with("cam_a.mp4", vec![selected("clip_01", 1, 5)]);
        no_words.transcript_hash = words_elsewhere.hash();
        let error = candidate_from_selection(
            &no_words,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&words_elsewhere),
        )
        .expect_err("the selected window has no words");
        assert!(matches!(error, Error::NoSelectionWords), "{error:?}");

        let transcript = Transcript::new(1, vec![word("inside", 1, 5)]);
        let mut past_end = selection_with("cam_a.mp4", vec![selected("clip_01", 7, 8)]);
        past_end.transcript_hash = transcript.hash();
        let error = candidate_from_selection(
            &past_end,
            &project,
            std::path::Path::new("."),
            std::slice::from_ref(&transcript),
        )
        .expect_err("the window starts past the asset");
        assert!(matches!(error, Error::StaleSelection { .. }), "{error:?}");
    }

    fn candidate() -> Candidate {
        Candidate {
            source: CandidateSource::Deterministic,
            asset: 1,
            asset_name: "cam_a.mp4".into(),
            start: Seconds::new(1, 2),
            end: Seconds::new(5, 2),
            words: Vec::new(),
            score: 1,
            rationale: "2 word(s), 0.5–2.5 s (2 s)".into(),
        }
    }

    #[test]
    fn keyed_crop_times_land_on_the_frame_grid() {
        let fps = Seconds::new(30000, 1001);
        let mut project = project_with_video();
        project.active_sequence_mut().fps = Some(fps);
        let key = nle_core::timeline::CropKey {
            at: Seconds::new(1, 2),
            x: 30.0,
            y: 0.0,
            w: 31.640_625,
            h: 100.0,
            ease: nle_core::timeline::Ease::Smoothstep,
        };
        let plan = build_plan_with_crop(&project, candidate(), vec![key]).expect("a keyed plan");
        let Action::AddEffect {
            effect: Effect::Crop { keys, .. },
            ..
        } = &plan.actions[2]
        else {
            panic!("the third action is a crop");
        };
        assert_eq!(
            keys[0].at,
            nle_core::frames_to_seconds(15, fps).expect("15 frames")
        );
    }

    #[test]
    fn an_out_of_frame_keyed_crop_is_refused_before_proposing() {
        let key = nle_core::timeline::CropKey {
            at: Seconds::from_integer(0),
            x: 68.4,
            y: 0.0,
            w: 31.640_625,
            h: 100.0,
            ease: nle_core::timeline::Ease::Smoothstep,
        };
        let error = build_plan_with_crop(&project_with_video(), candidate(), vec![key])
            .expect_err("x+w exceeds 100");
        assert!(error.to_string().contains("out of range"), "{error}");
    }

    #[test]
    fn a_keyed_crop_reaches_the_plan_action() {
        let key = nle_core::timeline::CropKey {
            at: Seconds::from_integer(0),
            x: 30.0,
            y: 0.0,
            w: 31.640_625,
            h: 100.0,
            ease: nle_core::timeline::Ease::Smoothstep,
        };
        let plan = build_plan_with_crop(&project_with_video(), candidate(), vec![key])
            .expect("a keyed plan");
        let Action::AddEffect {
            effect: Effect::Crop { keys, .. },
            ..
        } = &plan.actions[2]
        else {
            panic!("the third action is a crop: {:?}", plan.actions[2]);
        };
        assert_eq!(keys.len(), 1);
        assert_eq!(keys[0].x, 30.0);
        assert_eq!(keys[0].ease, nle_core::timeline::Ease::Smoothstep);
    }

    #[test]
    fn the_plan_deletes_the_base_sequence_and_pastes_one_cropped_clip() {
        let project = project_with_video();
        let plan = build_plan(&project, candidate()).expect("plan");
        assert_eq!(plan.target_sequence, 1);
        assert_eq!(plan.clip_id, project.next_clip_id().expect("next id"));
        assert!(matches!(
            plan.sequence_plan,
            IntentSequence::Derive {
                canvas: Some(CanvasPreset::Portrait9x16),
                fit: Some(Fit::Cover),
                ..
            }
        ));
        assert!(matches!(
            plan.actions[0],
            Action::Paste {
                segment: Some(Segment::Clip(_)),
                ripple: true,
                ..
            }
        ));
        assert!(matches!(
            plan.actions[1],
            Action::DeleteRange { start: 1, .. }
        ));
        assert!(matches!(
            plan.actions[2],
            Action::AddEffect {
                effect: Effect::Crop { .. },
                ..
            }
        ));
        assert!(matches!(
            plan.expectation.expect,
            Expectation::Cam { asset: Some(1), .. }
        ));
    }

    #[test]
    fn a_plan_with_no_source_sequence_creates_one_and_adds_a_track() {
        let mut project = project_with_video();
        project.sequences.clear();
        let plan = build_plan(&project, candidate()).expect("plan");
        assert_eq!(plan.target_sequence, 0);
        assert!(matches!(plan.sequence_plan, IntentSequence::Create { .. }));
        assert!(matches!(
            plan.actions[0],
            Action::TrackAdd {
                kind: TrackKind::Video
            }
        ));
    }

    #[test]
    fn a_pooled_asset_on_an_empty_sequence_is_refused_before_planning() {
        // The Carnation failure: media is pooled, but the active sequence has
        // no base clip and no explicit fps. Its rate is `None`, so a derive
        // inherits `None` and the export dies with "add a clip first".
        let project = project_with_pool_only();
        assert!(project.fps.is_none(), "the fixture starts without a rate");
        let error = build_plan(&project, candidate()).expect_err("no base rate");
        assert!(matches!(error, Error::NoBaseRate), "{error:?}");
        assert!(
            error.to_string().contains("set its fps explicitly"),
            "the refusal tells the human how to fix it: {error}"
        );
    }

    #[test]
    fn a_pool_pasted_video_clip_sets_the_sequence_rate() {
        // The engine's paste path adopts the inserted video clip's asset rate,
        // so a pasted base clip now clears the preflight.
        let project = project_with_pasted_clip();
        assert_eq!(
            project.active_sequence().fps,
            Some(Seconds::from_integer(30)),
            "a video-clip paste defines the rate"
        );
        build_plan(&project, candidate()).expect("the rate is set");
    }

    #[test]
    fn a_base_clip_supplies_the_rate_the_plan_derives_from() {
        let project = project_with_video();
        assert_eq!(project.fps, Some(Seconds::from_integer(30)));
        let plan = build_plan(&project, candidate()).expect("a base clip is plan-able");
        assert_eq!(plan.target_sequence, project.active_id());
        assert!(matches!(plan.sequence_plan, IntentSequence::Derive { .. }));
    }

    #[test]
    fn the_scope_covers_the_source_and_the_deleted_base_range() {
        let project = project_with_video();
        let base = project.active_sequence();
        let base_end = base.timeline.tracks[0].end();
        assert_eq!(base_end, Seconds::from_integer(2));
        let plan = build_plan(&project, candidate()).expect("plan");
        assert_eq!(
            plan.scope.ranges,
            vec![
                IntentRange::Source {
                    asset: 1,
                    start: Seconds::new(1, 2),
                    end: Seconds::new(5, 2),
                },
                IntentRange::Timeline {
                    sequence: base.id,
                    start: Seconds::from_integer(0),
                    end: base_end,
                },
            ],
            "the base-track delete is a timeline range, not only a source read"
        );
    }

    #[test]
    fn a_sub_frame_candidate_is_refused_before_it_becomes_actions() {
        let mut short = candidate();
        short.start = Seconds::from_integer(0);
        short.end = Seconds::new(1, 1000);
        let error = build_plan(&project_with_video(), short).expect_err("sub-frame window");
        assert!(matches!(error, Error::ShortCandidate), "{error:?}");
    }

    #[test]
    fn a_window_under_one_sequence_frame_is_refused_at_a_higher_asset_rate() {
        // 1/60 s is a whole frame of this asset, but the derive inherits the
        // source sequence's 24 fps grid, where it floors to zero frames.
        let mut project = project_with_video();
        project.media[0].probe.streams[0].r_frame_rate = Some("60/1".into());
        project.active_sequence_mut().fps = Some(Seconds::new(24, 1));
        let mut short = candidate();
        short.start = Seconds::from_integer(0);
        short.end = Seconds::new(1, 60);
        let error = build_plan(&project, short).expect_err("sub-frame window");
        assert!(matches!(error, Error::ShortCandidate), "{error:?}");
    }
}
