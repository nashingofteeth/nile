//! Deterministic transcript-run selection.
//!
//! This slice deliberately has no model. A candidate is a contiguous run of
//! transcript words that stays close together in time; longer runs win, then
//! earlier runs, then lower asset ids. A padded window must span at least one
//! whole frame on the target sequence's grid, so the paste/delete plan always
//! applies — even when the asset's own rate is higher than the sequence's.
//! The ordering is total, so the same project and transcript always produce
//! the same clip plan.

use nle_core::analysis::Transcript;
use nle_core::time::rational_ser;
use nle_core::{Asset, Project, Seconds, Word, format_seconds};
use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::judge_live::JudgeOptions;
use crate::pins::Corrections;

/// How a candidate was chosen.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CandidateSource {
    /// The deterministic transcript-run picker (no model call).
    #[default]
    Deterministic,
    /// A mined, human-reviewable selection.
    Selection,
}

/// One chosen source window and the words that justify it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Candidate {
    /// Pooled asset the window reads.
    pub asset: u32,
    /// The asset's file name, for a human reading the intent.
    pub asset_name: String,
    /// Inclusive source start, after padding and clamping.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Exclusive source end, after padding and clamping.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Non-contiguous moments for a composite; empty for one span.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub moments: Vec<CandidateMoment>,
    /// Words that form the run, in source order.
    pub words: Vec<Word>,
    /// Rank metadata: the run's word count for the picker, the inverse rank
    /// for a selection. `start` then `asset` break ties in the picker.
    pub score: u64,
    /// A short one-line explanation for the intent payload.
    pub rationale: String,
    /// Whether the picker or a mined selection produced this candidate.
    pub source: CandidateSource,
}

impl Candidate {
    /// The run's text, joined for a label or title.
    pub fn label(&self) -> String {
        self.words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Recompute the deterministic rationale/score after a window trim.
    ///
    /// A mined selection's rationale is the model's text; leave it alone.
    pub(crate) fn refresh_rationale(&mut self) {
        if self.source != CandidateSource::Deterministic {
            return;
        }
        let span = self.end - self.start;
        self.score = self.words.len() as u64;
        self.rationale = format!(
            "{} word(s), {}–{} s ({} s)",
            self.words.len(),
            format_seconds(&self.start),
            format_seconds(&self.end),
            format_seconds(&span)
        );
    }

    /// Whether the padded window floors to at least one whole frame at `fps`.
    /// A sub-frame window would make `insert` floor the paste to zero frames,
    /// leaving the following delete to remove material the plan did not mean.
    pub(crate) fn spans_a_frame(&self, fps: Seconds) -> bool {
        let Some(frame) = nle_core::frames_to_seconds(1, fps) else {
            return false;
        };
        self.spans().all(|(start, end)| end - start >= frame)
    }

    /// The source windows this candidate contributes, in order.
    ///
    /// One window for a normal pick; one per moment for a composite.
    pub fn spans(&self) -> impl Iterator<Item = (Seconds, Seconds)> + '_ {
        let moments: Vec<(Seconds, Seconds)> = if self.moments.is_empty() {
            vec![(self.start, self.end)]
        } else {
            self.moments
                .iter()
                .map(|moment| (moment.start, moment.end))
                .collect()
        };
        moments.into_iter()
    }

    /// Camera number from the asset name (`... CAM 3 01.mp4` -> 3).
    pub fn camera_number(&self) -> Option<u32> {
        camera_number(&self.asset_name)
    }

    /// Total source duration: the sum of moments, or the single span.
    pub fn duration(&self) -> Seconds {
        self.spans()
            .fold(Seconds::from_integer(0), |total, (start, end)| {
                total + (end - start)
            })
    }
}

/// One source window inside a composite candidate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CandidateMoment {
    /// Inclusive source start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Exclusive source end.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
}

/// The rate the plan's paste lands on: the target sequence's, not the asset's.
///
/// The plan derives from the source sequence with `fps: None`, so the derived
/// copy inherits its rate; a project with no sequence is created at the asset's
/// rate, and a sequence with no rate yet falls back to the asset's. Guarding on
/// the asset's rate instead would accept a window one high-rate source frame
/// long that the timeline then floors to zero frames.
pub(crate) fn timeline_fps(project: &Project, asset: &Asset) -> Option<Seconds> {
    if project.sequences.is_empty() {
        return asset.fps();
    }
    project.fps.or_else(|| asset.fps())
}

/// Which signal peaks the per-span crop window.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CropTarget {
    /// Warm/material region first, then vivid/motion (worker lock).
    Material,
    /// Changed-pixel centroid first, then material.
    Motion,
}

/// How runs are grouped and padded.
#[derive(Debug, Clone, PartialEq)]
pub struct SelectOptions {
    /// A gap larger than this starts a new run.
    pub max_gap: Seconds,
    /// A run longer than this is split, so a candidate stays a short clip.
    pub max_span: Seconds,
    /// Silent head/tail added around the chosen words.
    pub padding: Seconds,
    /// Prefer a mined selection over the deterministic run picker.
    pub use_selection: bool,
    /// Selection path relative to the workspace; `None` uses the default.
    pub selection_path: Option<std::path::PathBuf>,
    /// Zero-based index into `selection.clips` for a multi-clip selection.
    pub selection_index: usize,
    /// Subject-box analysis product for a keyed crop.
    pub crop_analysis: Option<String>,
    /// Pan the portrait crop to the per-frame work/motion signal.
    pub crop_motion: bool,
    /// Which crop signal wins.
    pub crop_target: CropTarget,
    /// Split a long overhead hold into close-up / overhead / close-up.
    /// Opt-in: the split helped clip_01 by one point but cost seven on the
    /// held-out clip_02, so the evaluator default is off.
    pub split_overhead: bool,
    /// Pick the work camera with the largest material area per span.
    pub material_view: bool,
    /// JSON windows that pin a camera after the judge (Jev decisions).
    pub camera_decisions: Option<std::path::PathBuf>,
    /// Alternate cameras from the media group when available.
    pub angles: bool,
    /// Longest hold on one camera before a cut.
    pub angle_hold: Seconds,
    /// Judge reply fixture for `--angles`; `None` uses the live call or the
    /// deterministic plan.
    pub angle_fixture: Option<std::path::PathBuf>,
    /// Live judge (contact sheet + `opencode`) for `--angles`.
    pub judge: Option<JudgeOptions>,
    /// Live judge calls per plan; the medoid camera plan wins.
    pub judge_samples: usize,
    /// Contact-sheet columns (must match the sheet prepared for the judge).
    pub judge_columns: u32,
    /// One judge per composite moment, in order; empty uses the program cuts.
    pub moment_judges: Vec<JudgeOptions>,
    /// Active human directives, appended to the live judge prompt.
    pub directives: Vec<String>,
    /// Hard camera pins/avoid notes from feedback.
    pub corrections: Option<Corrections>,
    /// CV per-camera scores for the judge/variety pass.
    pub per_cam: Option<std::path::PathBuf>,
    /// Per-frame CV rows for the gaze/work/cut-in backstops.
    pub frames: Option<std::path::PathBuf>,
    /// Face camera number.
    pub face_cam: u32,
    /// Two work camera numbers.
    pub work_cams: [u32; 2],
    /// Cameras the angle judge may name; empty allows every `CAM n` group.
    pub judge_cams: Vec<u32>,
    /// Diarized turns; with `--frames`, they steer the crop to a seat.
    pub turns: Option<std::path::PathBuf>,
    /// Manual speaker pins, `speaker -> left/right/off`.
    pub speaker_pins: std::collections::BTreeMap<String, crate::speakers::Side>,
    /// A show-level speaker-to-side map from `clipgen speakers`; without it
    /// the map is derived from the candidate's `--frames` window.
    pub speakers: Option<std::path::PathBuf>,
    /// A show-level seats map; without it seats are derived from `--frames`.
    pub subjects: Option<std::path::PathBuf>,
}

impl Default for SelectOptions {
    fn default() -> Self {
        Self {
            max_gap: Seconds::new(2, 5),
            max_span: Seconds::from_integer(4),
            padding: Seconds::new(1, 4),
            use_selection: true,
            selection_path: None,
            selection_index: 0,
            crop_analysis: None,
            crop_motion: false,
            crop_target: CropTarget::Material,
            split_overhead: false,
            material_view: false,
            camera_decisions: None,
            angles: false,
            angle_hold: Seconds::from_integer(8),
            angle_fixture: None,
            judge: None,
            judge_samples: 1,
            judge_columns: 3,
            moment_judges: Vec::new(),
            directives: Vec::new(),
            corrections: None,
            per_cam: None,
            frames: None,
            face_cam: 1,
            work_cams: [2, 3],
            judge_cams: Vec::new(),
            turns: None,
            speaker_pins: std::collections::BTreeMap::new(),
            speakers: None,
            subjects: None,
        }
    }
}

/// Rank every usable transcript run, best first.
///
/// A transcript whose asset is missing, has no picture, has no frame rate, or
/// has no duration contributes nothing; an empty transcript is skipped. A
/// padded window shorter than one whole frame on the target sequence's grid is
/// skipped: its paste would floor to zero frames. The result is deterministic
/// for a given project, transcript set and options.
pub fn rank_candidates(
    project: &Project,
    transcripts: &[Transcript],
    options: &SelectOptions,
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    for transcript in transcripts {
        let Some(asset) = project
            .media
            .iter()
            .find(|asset| asset.id == transcript.asset)
        else {
            continue;
        };
        let Some(size) = asset.video_size() else {
            continue;
        };
        if size.0 == 0 || size.1 == 0 {
            continue;
        }
        let Some(duration) = asset.duration() else {
            continue;
        };
        if duration <= Seconds::from_integer(0) {
            continue;
        }
        // A window must floor to at least one whole frame of the *target*
        // sequence's grid; without a rate there is no grid to prove that on.
        let Some(fps) = timeline_fps(project, asset) else {
            continue;
        };
        let asset_name = asset
            .path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_else(|| asset.path.to_string_lossy().into_owned());
        for run in runs(&transcript.words, options) {
            let Some(first) = run.first() else {
                continue;
            };
            let Some(last) = run.last() else {
                continue;
            };
            let mut start = first.start - options.padding;
            if start < Seconds::from_integer(0) {
                start = Seconds::from_integer(0);
            }
            start = crate::select::transcript::pad_sentence_start(&transcript.words, start);
            let mut end = last.end + options.padding;
            if end > duration {
                end = duration;
            }
            if end <= start {
                continue;
            }
            let span = end - start;
            let score = run.len() as u64;
            let rationale = format!(
                "{} word(s), {}–{} s ({} s)",
                run.len(),
                format_seconds(&start),
                format_seconds(&end),
                format_seconds(&span)
            );
            let candidate = Candidate {
                source: CandidateSource::Deterministic,
                asset: asset.id,
                asset_name: asset_name.clone(),
                start,
                end,
                moments: Vec::new(),
                words: run,
                score,
                rationale,
            };
            if !candidate.spans_a_frame(fps) {
                continue;
            }
            candidates.push(candidate);
        }
    }
    candidates.sort_by(|a, b| {
        b.score
            .cmp(&a.score)
            .then_with(|| a.start.cmp(&b.start))
            .then_with(|| a.asset.cmp(&b.asset))
    });
    candidates
}

/// Pick the best candidate, refusing an empty project or transcript set.
pub fn select_candidate(
    project: &Project,
    transcripts: &[Transcript],
    options: &SelectOptions,
) -> Result<Candidate, Error> {
    if transcripts.is_empty() {
        return Err(Error::NoTranscript);
    }
    rank_candidates(project, transcripts, options)
        .into_iter()
        .next()
        .ok_or(Error::NoCandidate)
}

/// Group sorted words into runs bounded by `max_gap` and `max_span`.
fn runs(words: &[Word], options: &SelectOptions) -> Vec<Vec<Word>> {
    let mut sorted: Vec<Word> = words.to_vec();
    sorted.sort_by(|a, b| {
        a.start
            .cmp(&b.start)
            .then_with(|| a.end.cmp(&b.end))
            .then_with(|| a.text.cmp(&b.text))
    });
    let mut runs: Vec<Vec<Word>> = Vec::new();
    for word in sorted {
        if word.end <= word.start || word.text.trim().is_empty() {
            continue;
        }
        let joins = runs.last().and_then(|run| {
            let first = run.first()?;
            let last = run.last()?;
            let gap = if word.start > last.end {
                word.start - last.end
            } else {
                Seconds::from_integer(0)
            };
            let span = word.end - first.start;
            (gap <= options.max_gap && span <= options.max_span).then_some(())
        });
        if joins.is_some() {
            runs.last_mut().expect("the run just matched").push(word);
        } else {
            runs.push(vec![word]);
        }
    }
    runs
}

/// Parse a camera number from an ATEM asset file name.
pub fn camera_number(name: &str) -> Option<u32> {
    let mut tokens = name.split_whitespace();
    while let Some(token) = tokens.next() {
        if token.eq_ignore_ascii_case("CAM") {
            return tokens.next()?.parse().ok();
        }
        if let Some(rest) = token
            .strip_prefix("CAM")
            .or_else(|| token.strip_prefix("cam"))
            && !rest.is_empty()
        {
            return rest.parse().ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::{Asset, Project};

    fn word(text: &str, start: (i64, i64), end: (i64, i64)) -> Word {
        Word {
            text: text.into(),
            start: Seconds::new(start.0, start.1),
            end: Seconds::new(end.0, end.1),
        }
    }

    fn project() -> Project {
        let mut project = Project::new();
        project.media.push(Asset {
            id: 1,
            path: "cam_a.mp4".into(),
            probe: nle_core::testing::Probe::new().duration("6").build(),
        });
        project
    }

    #[test]
    fn the_longest_run_wins_and_the_order_is_stable() {
        let transcript = Transcript::new(
            1,
            vec![
                word("first", (1, 5), (1, 2)),
                word("take", (1, 2), (4, 5)),
                word("second", (11, 5), (5, 2)),
                word("take", (5, 2), (3, 1)),
                word("is", (3, 1), (16, 5)),
                word("better", (16, 5), (4, 1)),
                word("third", (9, 2), (5, 1)),
            ],
        );
        let ranked = rank_candidates(
            &project(),
            std::slice::from_ref(&transcript),
            &SelectOptions::default(),
        );
        assert_eq!(ranked.len(), 3, "{ranked:?}");
        assert_eq!(ranked[0].label(), "second take is better");
        assert_eq!(ranked[0].start, Seconds::new(39, 20));
        assert_eq!(ranked[0].end, Seconds::new(17, 4));
        assert_eq!(
            ranked,
            rank_candidates(&project(), &[transcript], &SelectOptions::default()),
            "the same inputs rank the same way"
        );
        assert_eq!(
            select_candidate(&project(), &[], &SelectOptions::default())
                .unwrap_err()
                .to_string(),
            "no transcript is stored in the project's analysis state"
        );
    }

    #[test]
    fn equal_word_counts_prefer_the_earlier_run() {
        // The earlier run covers less than a whole second even after padding;
        // the later one covers two. Under the old "span first" rank the later
        // run won, which contradicted SKILL.md's "ties: earlier start".
        let transcript = Transcript::new(
            1,
            vec![
                word("early", (1, 2), (3, 5)),
                word("one", (3, 5), (9, 10)),
                word("late", (3, 1), (7, 2)),
                word("run", (7, 2), (23, 5)),
            ],
        );
        let ranked = rank_candidates(
            &project(),
            std::slice::from_ref(&transcript),
            &SelectOptions::default(),
        );
        assert_eq!(ranked.len(), 2, "{ranked:?}");
        assert_eq!(ranked[0].label(), "early one");
        assert_eq!(ranked[1].label(), "late run");
        assert_eq!(ranked[0].score, ranked[1].score, "the same word count");
        assert_eq!(
            select_candidate(&project(), &[transcript], &SelectOptions::default())
                .expect("a candidate")
                .label(),
            "early one"
        );
    }

    #[test]
    fn a_window_shorter_than_one_frame_is_skipped() {
        let options = SelectOptions {
            padding: Seconds::from_integer(0),
            ..SelectOptions::default()
        };
        let tiny = Transcript::new(1, vec![word("blink", (0, 1), (1, 1000))]);
        assert_eq!(
            select_candidate(&project(), std::slice::from_ref(&tiny), &options)
                .unwrap_err()
                .to_string(),
            "no transcript run covers a pooled video asset"
        );

        let mixed = Transcript::new(
            1,
            vec![
                word("blink", (0, 1), (1, 1000)),
                word("spoken", (3, 1), (7, 2)),
            ],
        );
        let ranked = rank_candidates(&project(), std::slice::from_ref(&mixed), &options);
        assert_eq!(ranked.len(), 1, "{ranked:?}");
        assert_eq!(ranked[0].label(), "spoken");
    }

    #[test]
    fn a_window_shorter_than_one_timeline_frame_is_skipped_at_a_higher_asset_rate() {
        // One 60 fps source frame is 0.4 of a 24 fps timeline frame. The paste
        // lands on the sequence's grid, so `insert` would floor it to zero.
        let options = SelectOptions {
            padding: Seconds::from_integer(0),
            ..SelectOptions::default()
        };
        let blink = Transcript::new(1, vec![word("blink", (0, 1), (1, 60))]);
        let slow = mixed_rate_project();
        assert!(
            rank_candidates(&slow, std::slice::from_ref(&blink), &options).is_empty(),
            "a 60 fps asset frame is not a 24 fps timeline frame"
        );

        // The same window is exactly one frame of a 60 fps timeline.
        let mut fast = mixed_rate_project();
        fast.active_sequence_mut().fps = Some(Seconds::new(60, 1));
        assert_eq!(rank_candidates(&fast, &[blink], &options).len(), 1);
    }

    /// The transcript's asset runs at 60 fps, but the source sequence is 24.
    fn mixed_rate_project() -> Project {
        let mut project = project();
        project.media[0].probe.streams[0].r_frame_rate = Some("60/1".into());
        project.active_sequence_mut().fps = Some(Seconds::new(24, 1));
        project
    }

    #[test]
    fn deterministic_padding_does_not_open_mid_sentence() {
        let transcript = Transcript::new(
            1,
            vec![
                word("Previous.", (2, 1), (9, 2)),
                word("Target", (5, 1), (26, 5)),
                word("answer.", (26, 5), (11, 2)),
            ],
        );
        let options = SelectOptions {
            max_gap: Seconds::new(2, 5),
            max_span: Seconds::from_integer(4),
            padding: Seconds::new(3, 2),
            ..SelectOptions::default()
        };
        let ranked = rank_candidates(&project(), std::slice::from_ref(&transcript), &options);
        assert_eq!(ranked[0].label(), "Target answer.");
        assert_eq!(
            ranked[0].start,
            Seconds::from_integer(2),
            "1.5 s of padding before 5.0 lands inside 'Previous.', so open at its head"
        );
    }
}
