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
use nle_core::{Anchor, Annotation, AnnotationStatus, Project, Seconds, SourceRef, secs_f64};
use nle_expert_kit::{Case, CaseState, CaseStore};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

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
    /// Annotation provenance time, so a recycled id is a new note.
    pub annotation_at: u64,
    /// Sequence the note belongs to.
    pub sequence: u32,
    /// Timeline/source position in milliseconds.
    pub time_ms: i64,
    /// Which clock `time_ms` uses (timeline, source asset, group).
    pub clock: String,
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
    /// Annotation cases retired because the note is gone.
    pub retired: usize,
    /// Cases dismissed by `--dismiss`.
    pub dismissed: usize,
    /// Cases reopened by `--reopen`.
    pub reopened: usize,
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
            let (time_ms, clock) = annotation_time(project, annotation)?;
            Some(Note {
                annotation: annotation.id,
                annotation_at: annotation.provenance.at,
                sequence: annotation.sequence,
                time_ms,
                clock,
                category: infer_category(text),
                text: text.to_string(),
                resolved: annotation.status == AnnotationStatus::Resolved,
            })
        })
        .collect()
}

/// Create or update a case for every note. Human-created/dismissed cases are
/// never touched; notes at one moment become one case whose state is addressed
/// only when every note there is resolved.
pub fn sync_cases(store: &CaseStore, notes: &[Note]) -> Result<FeedbackSummary, Error> {
    let mut cases = store.list()?;
    let mut summary = FeedbackSummary {
        notes: notes.len(),
        ..FeedbackSummary::default()
    };
    let mut sorted = notes.to_vec();
    sorted.sort_by(|a, b| {
        (
            a.sequence,
            a.category.as_str(),
            a.clock.as_str(),
            a.time_ms,
            a.annotation,
        )
            .cmp(&(
                b.sequence,
                b.category.as_str(),
                b.clock.as_str(),
                b.time_ms,
                b.annotation,
            ))
    });
    let mut groups: Vec<Vec<Note>> = Vec::new();
    for note in sorted {
        let joins = groups.last().is_some_and(|group| {
            let first = &group[0];
            first.sequence == note.sequence
                && first.category == note.category
                && first.clock == note.clock
                && (first.time_ms - note.time_ms).abs() <= REOPEN_TOLERANCE_MS
        });
        if joins {
            groups
                .last_mut()
                .expect("the group just matched")
                .push(note);
        } else {
            groups.push(vec![note]);
        }
    }
    for group in groups {
        let note = group
            .iter()
            .max_by_key(|note| note.annotation)
            .expect("a group has at least one note");
        let resolved = group.iter().all(|note| note.resolved);
        let existing = cases
            .iter()
            .position(|case| {
                annotation_case(case).is_some_and(|data| {
                    data.annotation == note.annotation
                        && data.annotation_at == note.annotation_at
                        && data.category == note.category
                })
            })
            .or_else(|| {
                cases.iter().position(|case| {
                    annotation_case(case).is_some_and(|data| {
                        data.sequence == note.sequence
                            && data.category == note.category
                            && data.clock == note.clock
                            && (data.time_ms - note.time_ms).abs() <= REOPEN_TOLERANCE_MS
                    })
                })
            });
        let state = if resolved {
            CaseState::Addressed
        } else {
            CaseState::Open
        };
        let title = format!("{}: {}", note.category.as_str(), truncate(&note.text, 80));
        let data = serde_json::json!({
            "source": "annotation",
            "annotation": note.annotation,
            "annotation_at": note.annotation_at,
            "sequence": note.sequence,
            "time_ms": note.time_ms,
            "clock": note.clock,
            "category": note.category,
            "text": note.text,
            "resolved": resolved,
        });
        if let Some(index) = existing {
            let mut case = cases[index].clone();
            if case.state == CaseState::Dismissed {
                let retired = case.data.get("retired") == Some(&serde_json::Value::Bool(true));
                if !retired {
                    continue;
                }
            }
            case.title = title;
            case.state = state;
            case.data = data;
            let case = store.update(case)?;
            cases[index] = case;
            summary.updated += 1;
        } else {
            let base = format!("feedback_a{}_{}", note.annotation, note.category.as_str());
            let mut id = base.clone();
            let mut suffix = 2;
            while cases.iter().any(|case| case.id == id) {
                id = format!("{base}_{suffix}");
                suffix += 1;
            }
            let case = Case::new(id, title, state).with_data(data);
            let case = store.add(case)?;
            cases.push(case);
            summary.created += 1;
        }
    }
    Ok(summary)
}

/// Dismiss and reopen cases in one batch.
///
/// Every id is validated before any write, and reopening clears the `retired`
/// mark, so a manual dismissal can re-enter the loop. The two sets may not
/// overlap.
pub fn set_case_states(
    store: &CaseStore,
    dismiss: &[String],
    reopen: &[String],
) -> Result<(usize, usize), Error> {
    if let Some(id) = dismiss.iter().find(|id| reopen.contains(id)) {
        return Err(Error::Invalid(format!(
            "case {id:?} cannot be both dismissed and reopened"
        )));
    }
    let mut changes: Vec<(Case, CaseState)> = Vec::new();
    for (ids, state) in [(dismiss, CaseState::Dismissed), (reopen, CaseState::Open)] {
        for id in ids {
            changes.push((store.get(id)?, state));
        }
    }
    let (mut dismissed, mut reopened) = (0, 0);
    for (mut case, state) in changes {
        let mut changed = false;
        if state == CaseState::Open
            && let Some(object) = case.data.as_object_mut()
            && object.remove("retired").is_some()
        {
            changed = true;
        }
        if case.state != state {
            case.state = state;
            changed = true;
        }
        if !changed {
            continue;
        }
        store.update(case)?;
        match state {
            CaseState::Dismissed => dismissed += 1,
            CaseState::Open => reopened += 1,
            _ => {}
        }
    }
    Ok((dismissed, reopened))
}

/// Retire annotation cases whose note key no longer exists in the project.
pub fn retire_removed_cases(
    store: &CaseStore,
    sequence: Option<u32>,
    live: &BTreeSet<(u32, u64)>,
) -> Result<usize, Error> {
    let mut retired = 0;
    for mut case in store.list()? {
        if case.state == CaseState::Dismissed {
            continue;
        }
        let Some(data) = annotation_case(&case) else {
            continue;
        };
        if sequence.is_some_and(|sequence| data.sequence != sequence) {
            continue;
        }
        if live.contains(&(data.annotation, data.annotation_at)) {
            continue;
        }
        case.state = CaseState::Dismissed;
        if let Some(object) = case.data.as_object_mut() {
            object.insert("retired".into(), serde_json::Value::Bool(true));
        }
        store.update(case)?;
        retired += 1;
    }
    Ok(retired)
}

/// The live `(annotation id, provenance time)` pairs in one scope.
pub fn live_annotation_keys(project: &Project, sequence: Option<u32>) -> BTreeSet<(u32, u64)> {
    project
        .annotations
        .iter()
        .filter(|annotation| sequence.is_none_or(|sequence| annotation.sequence == sequence))
        .map(|annotation| (annotation.id, annotation.provenance.at))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
struct AnnotationData {
    annotation: u32,
    #[serde(default)]
    annotation_at: u64,
    sequence: u32,
    time_ms: i64,
    #[serde(default)]
    clock: String,
    category: Category,
}

fn annotation_case(case: &Case) -> Option<AnnotationData> {
    if case.data.get("source")?.as_str()? != "annotation" {
        return None;
    }
    serde_json::from_value(case.data.clone()).ok()
}

fn annotation_time(project: &Project, annotation: &Annotation) -> Option<(i64, String)> {
    match &annotation.anchor {
        Anchor::Source { source, time } => {
            let clock = match source {
                SourceRef::Asset { id } => format!("source:{id}"),
                SourceRef::Group { id } => format!("group:{id}"),
            };
            Some((seconds_to_ms(time), clock))
        }
        Anchor::Sequence { time } => Some((seconds_to_ms(time), "timeline".into())),
        Anchor::Timeline { start, .. } => {
            let sequence = project.sequence(annotation.sequence)?;
            for track in &sequence.timeline.tracks {
                let mut at = Seconds::from_integer(0);
                for segment in &track.segments {
                    if let Segment::Clip(clip) = segment
                        && clip.id == start.clip
                    {
                        let offset = (start.source - clip.asset_in) / clip.speed;
                        return Some((seconds_to_ms(&(at + offset)), "timeline".into()));
                    }
                    at += segment.duration();
                }
            }
            None
        }
    }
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

    fn fixture(annotations: Vec<Annotation>) -> Project {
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
        let project = fixture(vec![note(7, "crop is too tight", AnnotationStatus::Open)]);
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
        let project = fixture(vec![note(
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
    fn dismissing_and_reopening_is_one_atomic_batch() {
        let project = fixture(vec![note(7, "crop is too tight", AnnotationStatus::Open)]);
        let notes = collect_notes(&project, None);
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        let id = store.list().expect("cases")[0].id.clone();

        assert_eq!(
            set_case_states(&store, std::slice::from_ref(&id), &[]).expect("dismiss"),
            (1, 0)
        );
        assert_eq!(store.get(&id).expect("case").state, CaseState::Dismissed);
        assert_eq!(
            set_case_states(&store, &[], std::slice::from_ref(&id)).expect("reopen"),
            (0, 1)
        );
        assert_eq!(store.get(&id).expect("case").state, CaseState::Open);

        // One bad id in either list must leave the whole batch alone.
        assert!(set_case_states(&store, std::slice::from_ref(&id), &["missing".into()]).is_err());
        assert_eq!(
            store.get(&id).expect("case").state,
            CaseState::Open,
            "a bad id must not change an earlier one"
        );
        assert!(
            set_case_states(&store, std::slice::from_ref(&id), std::slice::from_ref(&id)).is_err(),
            "one case cannot be both dismissed and reopened"
        );
    }

    #[test]
    fn reopening_clears_the_retired_mark() {
        let (_dir, store) = store();
        let mut case = Case::new("retired", "Retired", CaseState::Dismissed);
        case.data = serde_json::json!({"source": "annotation", "retired": true});
        store.add(case).expect("case");
        assert_eq!(
            set_case_states(&store, &[], &["retired".into()]).expect("reopen"),
            (0, 1)
        );
        let case = store.get("retired").expect("case");
        assert_eq!(case.state, CaseState::Open);
        assert!(
            case.data.get("retired").is_none(),
            "the retired filter must not hide a reopened case"
        );
    }

    #[test]
    fn two_notes_keep_the_case_open_until_both_resolve() {
        let project = fixture(vec![
            note(1, "crop is too tight", AnnotationStatus::Open),
            note(2, "crop still too tight", AnnotationStatus::Open),
        ]);
        let mut notes = collect_notes(&project, None);
        assert_eq!(notes.len(), 2);
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        assert_eq!(store.list().expect("cases")[0].state, CaseState::Open);

        notes[1].resolved = true;
        sync_cases(&store, &notes).expect("sync");
        assert_eq!(
            store.list().expect("cases")[0].state,
            CaseState::Open,
            "one open note keeps it open"
        );
        notes[0].resolved = true;
        sync_cases(&store, &notes).expect("sync");
        assert_eq!(store.list().expect("cases")[0].state, CaseState::Addressed);
    }

    #[test]
    fn source_clock_cameras_stay_apart() {
        let source = |annotation: u32, asset: u32| Annotation {
            anchor: Anchor::Source {
                source: SourceRef::Asset { id: asset },
                time: Seconds::from_integer(2),
            },
            ..note(annotation, "audio is out of sync", AnnotationStatus::Open)
        };
        let project = fixture(vec![source(1, 1), source(2, 2)]);
        let notes = collect_notes(&project, None);
        let (_dir, store) = store();
        let summary = sync_cases(&store, &notes).expect("sync");
        assert_eq!(
            summary.created, 2,
            "different cameras are different moments"
        );
    }

    #[test]
    fn a_dangling_anchor_is_skipped_and_a_track_two_note_is_track_local() {
        let dangling = Annotation {
            anchor: Anchor::Timeline {
                start: ClipPoint {
                    clip: 99,
                    source: Seconds::from_integer(1),
                },
                end: ClipPoint {
                    clip: 99,
                    source: Seconds::from_integer(1),
                },
            },
            ..note(1, "crop is too tight", AnnotationStatus::Open)
        };
        let project = fixture(vec![dangling]);
        assert!(collect_notes(&project, None).is_empty());

        let mut project = fixture(vec![]);
        project
            .active_sequence_mut()
            .timeline
            .add_track(TrackKind::Video);
        project.active_sequence_mut().timeline.tracks[1]
            .segments
            .push(Segment::Clip(Clip::new(
                2,
                2,
                Seconds::from_integer(0),
                Seconds::from_integer(10),
            )));
        let second = Annotation {
            anchor: Anchor::Timeline {
                start: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(3),
                },
                end: ClipPoint {
                    clip: 2,
                    source: Seconds::from_integer(3),
                },
            },
            ..note(2, "crop is too tight", AnnotationStatus::Open)
        };
        project.annotations = vec![second];
        let notes = collect_notes(&project, None);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].time_ms, 3000, "track 2 starts at zero");
    }

    #[test]
    fn a_removed_note_retires_its_case() {
        let project = fixture(vec![note(1, "crop is too tight", AnnotationStatus::Open)]);
        let notes = collect_notes(&project, None);
        let live = live_annotation_keys(&project, Some(1));
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        assert_eq!(
            retire_removed_cases(&store, Some(1), &live).expect("retire"),
            0
        );
        let retired = retire_removed_cases(&store, Some(1), &BTreeSet::new()).expect("retire");
        assert_eq!(retired, 1);
        let case = &store.list().expect("cases")[0];
        assert_eq!(case.state, CaseState::Dismissed);
        assert_eq!(case.data["retired"], serde_json::Value::Bool(true));
    }

    #[test]
    fn a_recycled_annotation_id_does_not_merge_old_feedback() {
        let old = Note {
            annotation: 1,
            annotation_at: 10,
            sequence: 1,
            time_ms: 0,
            clock: "timeline".into(),
            category: Category::Crop,
            text: "old note".into(),
            resolved: false,
        };
        let new = Note {
            annotation: 1,
            annotation_at: 20,
            time_ms: 5_000,
            text: "new note".into(),
            ..old.clone()
        };
        let (_dir, store) = store();
        sync_cases(&store, &[old, new]).expect("sync");
        assert_eq!(store.list().expect("cases").len(), 2);
    }

    #[test]
    fn a_clock_change_between_notes_does_not_split_the_timeline_group() {
        let project_note = note(1, "audio is out of sync", AnnotationStatus::Open);
        let source_note = Annotation {
            anchor: Anchor::Source {
                source: SourceRef::Asset { id: 1 },
                time: Seconds::from_integer(2),
            },
            ..note(2, "audio is out of sync", AnnotationStatus::Open)
        };
        let later = note(3, "audio is still out of sync", AnnotationStatus::Resolved);
        let project = fixture(vec![project_note, source_note, later]);
        let notes = collect_notes(&project, None);
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        let cases = store.list().expect("cases");
        let timeline = cases
            .iter()
            .find(|case| case.data["clock"] == "timeline")
            .expect("a timeline case");
        assert_eq!(
            timeline.state,
            CaseState::Open,
            "the earlier open timeline note still counts"
        );
    }

    #[test]
    fn a_readded_note_reopens_a_retired_case() {
        let project = fixture(vec![note(1, "crop is too tight", AnnotationStatus::Open)]);
        let notes = collect_notes(&project, None);
        let (_dir, store) = store();
        sync_cases(&store, &notes).expect("sync");
        retire_removed_cases(&store, Some(1), &BTreeSet::new()).expect("retire");
        assert_eq!(store.list().expect("cases")[0].state, CaseState::Dismissed);

        let mut readded = notes;
        readded[0].annotation_at += 1;
        let summary = sync_cases(&store, &readded).expect("reopen");
        assert_eq!(summary.created, 0);
        assert_eq!(summary.updated, 1);
        let case = &store.list().expect("cases")[0];
        assert_eq!(case.state, CaseState::Open);
        assert!(case.data.get("retired").is_none(), "the marker is cleared");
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
        let project = fixture(vec![annotation]);
        assert!(collect_notes(&project, None).is_empty());
    }
    #[test]
    fn a_sequence_marker_uses_its_absolute_time() {
        let marker = Annotation {
            kind: AnnotationKind::Marker {
                text: Some("intro".into()),
            },
            anchor: Anchor::Sequence {
                time: Seconds::from_integer(2),
            },
            ..note(1, "intro", AnnotationStatus::Open)
        };
        let project = fixture(vec![marker]);
        let notes = collect_notes(&project, None);
        assert_eq!(notes.len(), 1);
        assert_eq!(notes[0].time_ms, 2000);
        assert_eq!(notes[0].clock, "timeline");
    }
}
