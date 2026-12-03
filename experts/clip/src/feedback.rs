//! Feedback cases: turn human annotations into the expert's case registry.
//!
//! nile owns the note; the expert owns the diagnosis. A note/marker with text
//! becomes a case with a stable category and time, and a resolved annotation
//! advances the case to `addressed`. Cases are matched by sequence, category
//! and a quarter-second window, so re-flagging the same instant reopens one
//! case instead of producing twins.
//!
//! This is the deterministic annotation path, not clipgen's mpv flag watcher:
//! it never guesses a correction, and human/dismissed cases are left alone.

use nle_core::timeline::Segment;
use nle_core::{Anchor, Annotation, AnnotationStatus, Project, Seconds, secs_f64};
use nle_expert_kit::{Case, CaseState, CaseStore};
use serde::{Deserialize, Serialize};

use crate::error::Error;

/// How far apart two notes may be and still count as the same moment.
pub const REOPEN_TOLERANCE_MS: i64 = 250;

/// A feedback category inferred from the note text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// A/V sync.
    Sync,
    /// Level, clicks, echo.
    Audio,
    /// Brightness/flicker.
    Exposure,
    /// Camera choice or cut.
    Angle,
    /// Crop/framing.
    Crop,
    /// Entry/exit or filler.
    Timing,
    /// Anything else.
    Other,
}

impl Category {
    /// Stable lowercase name used in case ids.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sync => "sync",
            Self::Audio => "audio",
            Self::Exposure => "exposure",
            Self::Angle => "angle",
            Self::Crop => "crop",
            Self::Timing => "timing",
            Self::Other => "other",
        }
    }
}

/// Infer a category from the note text.
pub fn infer_category(note: &str) -> Category {
    let text = note.to_lowercase();
    let has = |needles: &[&str]| needles.iter().any(|needle| text.contains(needle));
    if has(&[
        "sync",
        "desync",
        "out of sync",
        "lips",
        "mouth",
        "ahead",
        "behind",
        "stutt",
        "freez",
        "repeat",
        "dupl",
        "relay",
        "delay",
    ]) {
        return Category::Sync;
    }
    if has(&[
        "pop", "click", "hiss", "audio", "sound", "volume", "loud", "quiet", "echo", "muffled",
    ]) {
        return Category::Audio;
    }
    let words: Vec<&str> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    if words.iter().any(|word| {
        matches!(
            *word,
            "bright"
                | "brighter"
                | "brightness"
                | "flicker"
                | "flickering"
                | "exposure"
                | "expo"
                | "flash"
                | "flashing"
                | "light"
                | "lighting"
        )
    }) {
        return Category::Exposure;
    }
    if has(&[
        "angle",
        "camera",
        "cam ",
        "cam1",
        "cam2",
        "cam3",
        "shot",
        "close-up",
        "closeup",
        "wide",
        "cut to",
        "switch",
        "lingering",
        "linger",
    ]) {
        return Category::Angle;
    }
    if has(&[
        "crop",
        "zoom",
        "pan",
        "center",
        "centre",
        "framing",
        "framed",
        "subject",
        "too tight",
        "window",
        "to the left",
        "to the right",
        "nudge",
        "overcompensat",
    ]) {
        return Category::Crop;
    }
    if has(&[
        "clipped",
        "cut off",
        "silence",
        "pause",
        "word",
        "start",
        "end",
        "entry",
        "beginning",
        "ending",
        "random",
    ]) {
        return Category::Timing;
    }
    Category::Other
}

/// One annotation worth turning into a case.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    /// Annotation id.
    pub annotation: u32,
    /// Sequence the note belongs to.
    pub sequence: u32,
    /// Timeline/source position in milliseconds, when it could be resolved.
    pub time_ms: i64,
    /// Inferred category.
    pub category: Category,
    /// The human text.
    pub text: String,
    /// Whether the human resolved the annotation.
    pub resolved: bool,
}

/// Sync counts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FeedbackSummary {
    /// Cases created.
    pub created: usize,
    /// Existing cases updated.
    pub updated: usize,
    /// Notes examined.
    pub notes: usize,
}

/// Collect note/marker annotations (expectations are checks, not feedback).
pub fn collect_notes(project: &Project, sequence: Option<u32>) -> Vec<Note> {
    project
        .annotations
        .iter()
        .filter(|annotation| sequence.is_none_or(|sequence| annotation.sequence == sequence))
        .filter_map(|annotation| {
            let text = annotation.text()?.trim();
            if text.is_empty() {
                return None;
            }
            Some(Note {
                annotation: annotation.id,
                sequence: annotation.sequence,
                time_ms: annotation_time_ms(project, annotation),
                category: infer_category(text),
                text: text.to_string(),
                resolved: annotation.status == AnnotationStatus::Resolved,
            })
        })
        .collect()
}

/// Create or update a case for every note. Human-created/dismissed cases are
/// never touched.
pub fn sync_cases(store: &CaseStore, notes: &[Note]) -> Result<FeedbackSummary, Error> {
    let mut cases = store.list()?;
    let mut summary = FeedbackSummary {
        notes: notes.len(),
        ..FeedbackSummary::default()
    };
    let mut notes: Vec<&Note> = notes.iter().collect();
    notes.sort_by_key(|note| note.annotation);
    for note in notes {
        let existing = cases.iter().position(|case| {
            annotation_case(case).is_some_and(|data| {
                data.sequence == note.sequence
                    && data.category == note.category
                    && (data.time_ms - note.time_ms).abs() <= REOPEN_TOLERANCE_MS
            })
        });
        let state = if note.resolved {
            CaseState::Addressed
        } else {
            CaseState::Open
        };
        let title = format!("{}: {}", note.category.as_str(), truncate(&note.text, 80));
        let data = serde_json::json!({
            "source": "annotation",
            "annotation": note.annotation,
            "sequence": note.sequence,
            "time_ms": note.time_ms,
            "category": note.category,
            "text": note.text,
            "resolved": note.resolved,
        });
        if let Some(index) = existing {
            let mut case = cases[index].clone();
            if case.state == CaseState::Dismissed {
                continue;
            }
            case.title = title;
            case.state = state;
            case.data = data;
            let case = store.update(case)?;
            cases[index] = case;
            summary.updated += 1;
        } else {
            let id = format!("feedback_a{}_{}", note.annotation, note.category.as_str());
            let case = Case::new(id, title, state).with_data(data);
            let case = store.add(case)?;
            cases.push(case);
            summary.created += 1;
        }
    }
    Ok(summary)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
struct AnnotationData {
    sequence: u32,
    time_ms: i64,
    category: Category,
}

fn annotation_case(case: &Case) -> Option<AnnotationData> {
    if case.data.get("source")?.as_str()? != "annotation" {
        return None;
    }
    serde_json::from_value(case.data.clone()).ok()
}

fn annotation_time_ms(project: &Project, annotation: &Annotation) -> i64 {
    let time = match &annotation.anchor {
        Anchor::Source { time, .. } => *time,
        Anchor::Timeline { start, .. } => {
            let Some(sequence) = project.sequence(annotation.sequence) else {
                return 0;
            };
            let mut at = Seconds::from_integer(0);
            for track in &sequence.timeline.tracks {
                for segment in &track.segments {
                    if let Segment::Clip(clip) = segment
                        && clip.id == start.clip
                    {
                        return seconds_to_ms(&(at + (start.source - clip.asset_in) / clip.speed));
                    }
                    at += segment.duration();
                }
            }
            return 0;
        }
    };
    seconds_to_ms(&time)
}

fn seconds_to_ms(time: &Seconds) -> i64 {
    (secs_f64(time) * 1000.0).round() as i64
}

fn truncate(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    let mut out: String = text.chars().take(max.saturating_sub(1)).collect();
    out.push('…');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::Clip;
    use nle_core::{Actor, AnnotationKind, AnnotationStatus, ClipPoint, Provenance, TrackKind};

    fn note(id: u32, text: &str, status: AnnotationStatus) -> Annotation {
        Annotation {
            id,
            sequence: 1,
            kind: AnnotationKind::Note { text: text.into() },
            anchor: Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(2),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(2),
                },
            },
            provenance: Provenance {
                actor: Actor::Human,
                at: 0,
            },
            status,
        }
    }

    fn project(annotations: Vec<Annotation>) -> Project {
        let mut project = Project::new();
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        project.active_sequence_mut().timeline.tracks[0]
            .segments
            .push(Segment::Clip(Clip::new(
                1,
                1,
                Seconds::from_integer(0),
                Seconds::from_integer(10),
            )));
        project.annotations = annotations;
        project
    }

    fn store() -> (tempfile::TempDir, CaseStore) {
        let dir = tempfile::tempdir().expect("temp dir");
        let store = CaseStore::open(dir.path()).expect("case store");
        (dir, store)
    }

    #[test]
    fn categories_follow_the_note_text() {
        assert_eq!(infer_category("audio is out of sync"), Category::Sync);
        assert_eq!(infer_category("the click is loud"), Category::Audio);
        assert_eq!(infer_category("cam 2 is flickering"), Category::Exposure);
        assert_eq!(infer_category("cut to the wide"), Category::Angle);
        assert_eq!(infer_category("nudge the crop right"), Category::Crop);
        assert_eq!(infer_category("the ending is cut off"), Category::Timing);
        assert_eq!(infer_category("nice"), Category::Other);
    }

    #[test]
    fn a_note_becomes_an_open_case_and_a_reflag_reopens_it() {
        let project = project(vec![note(7, "crop is too tight", AnnotationStatus::Open)]);
        let notes = collect_notes(&project, None);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].time_ms, 2000);
        let (_dir, store) = store();
        let first = sync_cases(&store, &notes).expect("sync");
        assert_eq!(first.created, 1);
        let cases = store.list().expect("cases");
        assert_eq!(cases.len(), 1);
        assert_eq!(cases[0].state, CaseState::Open);

        let mut reopened = notes.clone();
        reopened[0].annotation = 8;
        reopened[0].time_ms += 100;
        let second = sync_cases(&store, &reopened).expect("resync");
        assert_eq!(second.updated, 1);
        assert_eq!(second.created, 0);
        assert_eq!(store.list().expect("cases").len(), 1);
    }

    #[test]
    fn a_resolved_note_addresses_the_case_and_dismissed_is_kept() {
        let project = project(vec![note(
            7,
            "crop is too tight",
            AnnotationStatus::Resolved,
        )]);
        let notes = collect_notes(&project, None);
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        assert_eq!(store.list().expect("cases")[0].state, CaseState::Addressed);

        let mut case = store.list().expect("cases")[0].clone();
        case.state = CaseState::Dismissed;
        store.update(case).expect("dismiss");
        let open = [Note {
            resolved: false,
            ..notes[0].clone()
        }];
        sync_cases(&store, &open).expect("sync");
        assert_eq!(
            store.list().expect("cases")[0].state,
            CaseState::Dismissed,
            "a human dismissal stays"
        );
    }

    #[test]
    fn expectations_are_checks_not_feedback() {
        let annotation = Annotation {
            kind: AnnotationKind::Expectation {
                expect: nle_core::Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            ..note(1, "ignored", AnnotationStatus::Open)
        };
        let project = project(vec![annotation]);
        assert!(collect_notes(&project, None).is_empty());
    }
}
