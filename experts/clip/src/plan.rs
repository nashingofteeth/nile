//! Compile a candidate into a kit intent: sequence, actions, expectation.
//!
//! The plan is data, not a second timeline. Every edit is a catalog `Action`
//! and the sequence step is an `IntentSequence`; the kit sends both to nile,
//! which owns the model writes and the undo batch.

use nle_core::{Action, Intent, IntentExpectation, IntentScope, IntentSequence};
use nle_expert_kit::ExpertContext;
use serde::{Deserialize, Serialize};

use crate::angles::plan_angles;
use crate::candidate::{Candidate, SelectOptions, select_candidate};
use crate::crop_plan::{CropProvenance, crop_provenance, plan_crop_keys};
use crate::error::Error;
use crate::source::{candidate_from_selection, read_selection};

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
    let candidate = match selection {
        Some(selection) => {
            candidate_from_selection(&selection, &project, context.project_root(), &transcripts)?
        }
        None => select_candidate(&project, &transcripts, options)?,
    };
    let keys = plan_crop_keys(
        context,
        options.crop_analysis.as_ref(),
        &candidate,
        &project,
    )?;
    let angles = if options.angles {
        plan_angles(&project, &candidate, options.angle_hold)
    } else {
        Vec::new()
    };
    let mut plan = build_plan_with_angles(&project, candidate, angles, keys)?;
    if let Some(hash) = options.crop_analysis.as_ref() {
        let crop = crop_provenance(hash, &plan);
        plan.brief = format!("{} Crop: {}.", plan.brief, crop.basis);
        plan.crop = Some(crop);
    }
    Ok(plan)
}

/// Read the expert's selection, treating an absent file as "no selection".
pub use crate::plan_build::{build_plan, build_plan_with_angles, build_plan_with_crop, propose};

#[cfg(test)]
mod tests {
    use super::*;
    use crate::candidate::CandidateSource;
    use crate::selection::{SelectedClip, Selection};
    use nle_core::Word;
    use nle_core::analysis::Transcript;
    use nle_core::media::{RawFormat, RawProbe, RawStream};
    use nle_core::timeline::{Effect, Segment};
    use nle_core::{
        Action, Anchor, Asset, CanvasPreset, Clip, ClipPoint, Expectation, Fit, IntentRange,
        IntentSequence, Project, Seconds, TrackKind,
    };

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
    fn a_create_plan_aligns_crop_keys_to_the_asset_rate() {
        let mut project = project_with_video();
        project.sequences.clear();
        project.media[0].probe.streams[0].r_frame_rate = Some("30000/1001".into());
        let fps = project.media[0].fps().expect("asset fps");
        let key = nle_core::timeline::CropKey {
            at: Seconds::new(1, 2),
            x: 30.0,
            y: 0.0,
            w: 31.640_625,
            h: 100.0,
            ease: nle_core::timeline::Ease::Smoothstep,
        };
        let plan = build_plan_with_crop(&project, candidate(), vec![key]).expect("a create plan");
        assert!(matches!(plan.sequence_plan, IntentSequence::Create { .. }));
        let keys = plan
            .actions
            .iter()
            .find_map(|action| match action {
                Action::AddEffect {
                    effect: Effect::Crop { keys, .. },
                    ..
                } => Some(keys),
                _ => None,
            })
            .expect("a crop action");
        assert_eq!(
            keys[0].at,
            nle_core::frames_to_seconds(15, fps).expect("15 frames")
        );
    }

    #[test]
    fn angle_spans_become_sequential_pastes_and_effects() {
        let mut project = project_with_video();
        let mut second = project.media[0].clone();
        second.id = 2;
        second.path = "cam_b.mp4".into();
        project.media.push(second);
        let angles = vec![
            crate::angles::AngleSpan {
                asset: 1,
                asset_name: "cam_a.mp4".into(),
                start: Seconds::new(1, 2),
                end: Seconds::new(3, 2),
            },
            crate::angles::AngleSpan {
                asset: 2,
                asset_name: "cam_b.mp4".into(),
                start: Seconds::new(3, 2),
                end: Seconds::new(5, 2),
            },
        ];
        let plan = build_plan_with_angles(&project, candidate(), angles, Vec::new())
            .expect("an angle plan");
        assert_eq!(plan.angles.len(), 2);
        assert_eq!(plan.clip_id, 1, "ids reset after the program delete");
        assert!(matches!(
            plan.actions[0],
            Action::DeleteRange {
                start: 0,
                end: 0,
                ..
            }
        ));
        assert!(matches!(
            plan.actions[1],
            Action::Paste {
                at: 0.0,
                segment: Some(Segment::Clip(_)),
                ..
            }
        ));
        assert!(matches!(
            plan.actions[2],
            Action::Paste {
                segment: Some(Segment::Clip(_)),
                ..
            }
        ));
        assert!(matches!(plan.actions[3], Action::AddEffect { clip: 1, .. }));
        assert!(matches!(plan.actions[4], Action::AddEffect { clip: 2, .. }));
        assert_eq!(plan.actions.len(), 5, "{:?}", plan.actions);
        assert_eq!(
            plan.scope.ranges.len(),
            3,
            "two sources plus the base delete"
        );
        assert!(matches!(
            plan.expectation.anchor,
            Anchor::Timeline {
                start: ClipPoint { clip: 1, source: _ },
                ..
            }
        ));
    }

    #[test]
    fn each_angle_uses_its_own_picture_aspect() {
        let mut project = project_with_video();
        let mut second = project.media[0].clone();
        second.id = 2;
        second.path = "cam_b.mp4".into();
        second.probe.streams[0].width = Some(1920);
        second.probe.streams[0].height = Some(1080);
        project.media.push(second);
        let angles = vec![
            crate::angles::AngleSpan {
                asset: 1,
                asset_name: "cam_a.mp4".into(),
                start: Seconds::new(1, 2),
                end: Seconds::new(3, 2),
            },
            crate::angles::AngleSpan {
                asset: 2,
                asset_name: "cam_b.mp4".into(),
                start: Seconds::new(3, 2),
                end: Seconds::new(5, 2),
            },
        ];
        let plan = build_plan_with_angles(&project, candidate(), angles, Vec::new())
            .expect("an angle plan");
        let width = |clip: u32| {
            plan.actions
                .iter()
                .find_map(|action| match action {
                    Action::AddEffect {
                        clip: id,
                        effect: Effect::Crop { w, .. },
                        ..
                    } if *id == clip => Some(*w),
                    _ => None,
                })
                .expect("a crop for the clip")
        };
        assert!((width(1) - 42.1875).abs() < 0.001, "4:3 -> 42.19%");
        assert!((width(2) - 31.640_625).abs() < 0.001, "16:9 -> 31.64%");
    }

    #[test]
    fn the_first_angle_keeps_the_keyed_crop() {
        let mut project = project_with_video();
        let mut second = project.media[0].clone();
        second.id = 2;
        second.path = "cam_b.mp4".into();
        project.media.push(second);
        let key = nle_core::timeline::CropKey {
            at: Seconds::from_integer(0),
            x: 30.0,
            y: 0.0,
            w: 31.640_625,
            h: 100.0,
            ease: nle_core::timeline::Ease::Smoothstep,
        };
        let angles = vec![
            crate::angles::AngleSpan {
                asset: 1,
                asset_name: "cam_a.mp4".into(),
                start: Seconds::new(1, 2),
                end: Seconds::new(3, 2),
            },
            crate::angles::AngleSpan {
                asset: 2,
                asset_name: "cam_b.mp4".into(),
                start: Seconds::new(3, 2),
                end: Seconds::new(5, 2),
            },
        ];
        let plan = build_plan_with_angles(&project, candidate(), angles, vec![key])
            .expect("a keyed angle plan");
        let first = plan
            .actions
            .iter()
            .find_map(|action| match action {
                Action::AddEffect {
                    clip: 1,
                    effect: Effect::Crop { keys, .. },
                    ..
                } => Some(keys),
                _ => None,
            })
            .expect("the first crop");
        assert_eq!(first.len(), 1, "the first angle keeps the key");
        let second = plan
            .actions
            .iter()
            .find_map(|action| match action {
                Action::AddEffect {
                    clip: 2,
                    effect: Effect::Crop { keys, .. },
                    ..
                } => Some(keys),
                _ => None,
            })
            .expect("the second crop");
        assert!(second.is_empty(), "later angles stay static");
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
