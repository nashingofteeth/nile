//! Show-level speaker-to-side map from diarization turns and face activity.
//!
//! A host's seat is fixed for the recording, so one map serves every clip.
//! This ports clipgen's pure `speakerSideMap`: during a speaker's turns, the
//! mouth on their side opens above its resting level while the listener's
//! stays near rest, so baseline-normalized mouth activity (MAR) separates the
//! two seats. A manual pin always wins; a fully pinned map is trusted outright.
//!
//! Sampling the faces and diarizing the audio stay external: `clipgen
//! speakers --frames FILE --turns FILE` consumes the same CV rows as
//! `subjects`/`verify` plus JSONL turns.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::frames::FrameSet;

/// A map below this confidence does not steer the crop.
pub const CONFIDENCE_FLOOR: f64 = 0.5;
/// No mouth motion on either side means the voice is off screen.
const OFFSCREEN_ACTIVITY_FLOOR: f64 = 0.005;

/// Which side a speaker sits on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Side {
    /// The left seat.
    Left,
    /// The right seat.
    Right,
    /// The voice has sampled frames but no mouth motion.
    Off,
    /// The voice has no sampled frames at all.
    Unknown,
}

impl Side {
    /// The wire name (`left`, `right`, `off`, `unknown`).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Right => "right",
            Self::Off => "off",
            Self::Unknown => "unknown",
        }
    }

    /// A human pin (`left`/`right`/`off`, never `unknown`).
    pub fn is_pin(self) -> bool {
        !matches!(self, Self::Unknown)
    }

    /// Parse a manual pin; `auto` is ignored.
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "left" => Some(Self::Left),
            "right" => Some(Self::Right),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

/// One diarized turn.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// Start, source seconds.
    pub start: f64,
    /// End, source seconds.
    pub end: f64,
    /// Diarizer speaker id (`speaker_0`).
    pub speaker: String,
}

/// Read a JSON array or JSONL turns file.
pub fn read_turns(path: &Path) -> Result<Vec<Turn>, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let text = String::from_utf8(bytes).map_err(|error| {
        Error::Invalid(format!("{} is not UTF-8 turns: {error}", path.display()))
    })?;
    if text.trim_start().starts_with('[') {
        return serde_json::from_str(&text).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: error.to_string(),
        });
    }
    let mut turns = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let turn: Turn = serde_json::from_str(line).map_err(|error| Error::Json {
            path: path.to_path_buf(),
            detail: format!("line {}: {error}", index + 1),
        })?;
        turns.push(turn);
    }
    Ok(turns)
}

/// Read a show-level map written by `clipgen speakers`.
pub fn read_speaker_map(path: &Path) -> Result<SpeakerMap, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

/// The show-level map.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpeakerMap {
    /// Speaker id to side.
    pub side_map: BTreeMap<String, Side>,
    /// How far apart the observed sides leaned, 0..1.
    pub confidence: f64,
    /// Human-facing explanation.
    pub basis: String,
    /// The pins that were applied, when any.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub manual: BTreeMap<String, Side>,
}

/// Use this much normalized activity margin to trust a turn's side.
const VOTE_MARGIN: f64 = 0.01;
/// Normalized left/right margin that counts as full evidence confidence.
const EVIDENCE_MARGIN: f64 = 0.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Metric {
    Motion,
    Mar,
}

impl Metric {
    fn value(self, face: &crate::frames::Face) -> Option<f64> {
        let value = match self {
            Self::Motion => face.mouth_motion,
            Self::Mar => face.mar,
        };
        value.filter(|value| value.is_finite())
    }
}

#[derive(Debug, Clone, Copy)]
struct Signal {
    t: f64,
    left: f64,
    right: f64,
}

#[derive(Debug, Clone)]
struct Evidence {
    speaker: String,
    spoken: f64,
    observed: usize,
    votes_left: usize,
    votes_right: usize,
    margin: f64,
    confidence: f64,
    activity: f64,
}

impl Evidence {
    fn side(&self) -> Side {
        if self.votes_left > self.votes_right {
            Side::Left
        } else if self.votes_right > self.votes_left {
            Side::Right
        } else if self.margin > 0.0 {
            Side::Left
        } else if self.margin < 0.0 {
            Side::Right
        } else {
            Side::Unknown
        }
    }
}

fn quantile(values: &[f64], p: f64, empty: f64) -> f64 {
    if values.is_empty() {
        return empty;
    }
    let index = ((p * values.len() as f64).floor() as usize).min(values.len() - 1);
    values[index]
}

fn assign(map: &mut BTreeMap<String, Side>, order: &mut Vec<String>, speaker: &str, side: Side) {
    if map.insert(speaker.to_string(), side).is_none() {
        order.push(speaker.to_string());
    }
}

fn signals_for(frames: &FrameSet, metric: Metric) -> Vec<Signal> {
    let mut signals = Vec::new();
    for rows in frames.values() {
        for frame in rows {
            let Some(t) = frame.t.filter(|t| t.is_finite()) else {
                continue;
            };
            let mut left: Option<f64> = None;
            let mut right: Option<f64> = None;
            for face in &frame.faces {
                let Some(value) = metric.value(face) else {
                    continue;
                };
                let Some(x) = face.x.filter(|x| x.is_finite()) else {
                    continue;
                };
                if x < 0.5 {
                    left = Some(left.map_or(value, |current| current.max(value)));
                } else {
                    right = Some(right.map_or(value, |current| current.max(value)));
                }
            }
            if let (Some(left), Some(right)) = (left, right) {
                signals.push(Signal { t, left, right });
            }
        }
    }
    signals.sort_by(|left, right| left.t.total_cmp(&right.t));
    signals
}

fn metric_evidence(
    speakers: &[String],
    turns: &[Turn],
    frames: &FrameSet,
    metric: Metric,
) -> Option<BTreeMap<String, Evidence>> {
    let signals = signals_for(frames, metric);
    if signals.len() < 2 {
        return None;
    }
    let mut lefts: Vec<f64> = signals.iter().map(|signal| signal.left).collect();
    let mut rights: Vec<f64> = signals.iter().map(|signal| signal.right).collect();
    lefts.sort_by(f64::total_cmp);
    rights.sort_by(f64::total_cmp);
    let left_base = quantile(&lefts, 0.15, 0.0);
    let right_base = quantile(&rights, 0.15, 0.0);
    // One shared scale: a side's tiny noise range must not be normalized up
    // to look like the other side's real speech activity.
    let mut pooled: Vec<f64> = signals
        .iter()
        .flat_map(|signal| [signal.left, signal.right])
        .collect();
    pooled.sort_by(f64::total_cmp);
    let range = (quantile(&pooled, 0.9, 1.0) - quantile(&pooled, 0.15, 0.0)).max(1e-3);
    let mut out = BTreeMap::new();
    for speaker in speakers {
        let mut spoken = 0.0;
        let mut observed = 0usize;
        let mut votes_left = 0usize;
        let mut votes_right = 0usize;
        let mut margin_sum = 0.0;
        let mut activity_sum = 0.0;
        for turn in turns.iter().filter(|turn| &turn.speaker == speaker) {
            spoken += turn.end - turn.start;
            if turn.end - turn.start < 1.0 {
                continue;
            }
            let window: Vec<&Signal> = signals
                .iter()
                .filter(|signal| signal.t >= turn.start - 0.5 && signal.t <= turn.end + 0.5)
                .collect();
            if window.len() < 2 {
                continue;
            }
            let left = window
                .iter()
                .map(|signal| ((signal.left - left_base) / range).max(0.0))
                .sum::<f64>()
                / window.len() as f64;
            let right = window
                .iter()
                .map(|signal| ((signal.right - right_base) / range).max(0.0))
                .sum::<f64>()
                / window.len() as f64;
            observed += 1;
            activity_sum += left.max(right);
            let margin = left - right;
            margin_sum += margin;
            if margin > VOTE_MARGIN {
                votes_left += 1;
            } else if margin < -VOTE_MARGIN {
                votes_right += 1;
            }
        }
        let mean_margin = if observed > 0 {
            margin_sum / observed as f64
        } else {
            0.0
        };
        let consistency = if observed > 0 {
            votes_left.max(votes_right) as f64 / observed as f64
        } else {
            0.0
        };
        let confidence = consistency * (mean_margin.abs() / EVIDENCE_MARGIN).min(1.0);
        out.insert(
            speaker.clone(),
            Evidence {
                speaker: speaker.clone(),
                spoken,
                observed,
                votes_left,
                votes_right,
                margin: mean_margin,
                confidence,
                activity: if observed > 0 {
                    activity_sum / observed as f64
                } else {
                    0.0
                },
            },
        );
    }
    Some(out)
}

fn strongest_evidence(
    speakers: &[String],
    turns: &[Turn],
    frames: &FrameSet,
) -> BTreeMap<String, Evidence> {
    let mut best: BTreeMap<String, Evidence> = BTreeMap::new();
    for metric in [Metric::Motion, Metric::Mar] {
        let Some(metrics) = metric_evidence(speakers, turns, frames, metric) else {
            continue;
        };
        for speaker in speakers {
            let Some(candidate) = metrics.get(speaker) else {
                continue;
            };
            let replace = best.get(speaker).is_none_or(|current| {
                candidate.confidence > current.confidence + 1e-12
                    || ((candidate.confidence - current.confidence).abs() <= 1e-12
                        && (
                            candidate.margin.abs(),
                            candidate.observed,
                            candidate.activity,
                        ) > (current.margin.abs(), current.observed, current.activity))
            });
            if replace {
                best.insert(speaker.clone(), candidate.clone());
            }
        }
    }
    for speaker in speakers {
        best.entry(speaker.clone()).or_insert_with(|| Evidence {
            speaker: speaker.clone(),
            spoken: turns
                .iter()
                .filter(|turn| &turn.speaker == speaker)
                .map(|turn| turn.end - turn.start)
                .sum(),
            observed: 0,
            votes_left: 0,
            votes_right: 0,
            margin: 0.0,
            confidence: 0.0,
            activity: 0.0,
        });
    }
    best
}

/// Build the speaker-to-side map.
pub fn speaker_side_map(
    turns: &[Turn],
    frames: &FrameSet,
    manual: &BTreeMap<String, Side>,
) -> SpeakerMap {
    let mut speakers: Vec<String> = Vec::new();
    for turn in turns {
        if !speakers.contains(&turn.speaker) {
            speakers.push(turn.speaker.clone());
        }
    }
    // A manual map that pins every speaker is used outright.
    if !speakers.is_empty()
        && speakers
            .iter()
            .all(|speaker| manual.get(speaker).is_some_and(|side| side.is_pin()))
    {
        return SpeakerMap {
            side_map: manual.clone(),
            confidence: 1.0,
            basis: "manual mapping".into(),
            manual: manual.clone(),
        };
    }

    let evidence = strongest_evidence(&speakers, turns, frames);
    let mut per_speaker: Vec<Evidence> = speakers
        .iter()
        .filter_map(|speaker| evidence.get(speaker).cloned())
        .collect();
    if per_speaker.is_empty() {
        return SpeakerMap {
            side_map: BTreeMap::new(),
            confidence: 0.0,
            basis: "no speakers".into(),
            manual: manual.clone(),
        };
    }
    per_speaker.sort_by(|left, right| right.spoken.total_cmp(&left.spoken));

    let mut auto: BTreeMap<String, Side> = BTreeMap::new();
    let mut claims: BTreeMap<Side, Vec<(f64, f64, String)>> = BTreeMap::new();
    for stats in &per_speaker {
        let side = if stats.observed == 0 {
            Side::Unknown
        } else if stats.activity < OFFSCREEN_ACTIVITY_FLOOR {
            Side::Off
        } else {
            let wanted = stats.side();
            if wanted.is_pin() {
                claims.entry(wanted).or_default().push((
                    stats.confidence,
                    stats.spoken,
                    stats.speaker.clone(),
                ));
            }
            wanted
        };
        auto.insert(stats.speaker.clone(), side);
    }
    // One speaker per seat: when two speakers' own evidence claims the same
    // side, the stronger/dominant wins and the other is unknown rather than
    // forced opposite.
    let mut auto_confidences: Vec<f64> = Vec::new();
    for (_, mut side_claims) in claims {
        side_claims.sort_by(|left, right| {
            right
                .0
                .total_cmp(&left.0)
                .then(right.1.total_cmp(&left.1))
                .then(left.2.cmp(&right.2))
        });
        if let Some((confidence, _, winner)) = side_claims.first() {
            auto_confidences.push(*confidence);
            for (_, _, loser) in side_claims.iter().skip(1) {
                auto.insert(loser.clone(), Side::Unknown);
            }
            let _ = winner;
        }
    }
    let confidence = if auto_confidences.is_empty() {
        0.0
    } else {
        auto_confidences
            .iter()
            .copied()
            .fold(f64::INFINITY, f64::min)
            .clamp(0.0, 1.0)
    };

    let mut map: BTreeMap<String, Side> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    for stats in &per_speaker {
        if let Some(side @ (Side::Left | Side::Right)) = auto.get(&stats.speaker).copied() {
            assign(&mut map, &mut order, &stats.speaker, side);
        }
    }
    for stats in &per_speaker {
        if let Some(side @ (Side::Off | Side::Unknown)) = auto.get(&stats.speaker).copied() {
            assign(&mut map, &mut order, &stats.speaker, side);
        }
    }

    // Manual pins always win per speaker; a partial map overlays the auto
    // result without inflating its confidence.
    let mut applied = Vec::new();
    for (speaker, side) in manual {
        if !side.is_pin() {
            continue;
        }
        assign(&mut map, &mut order, speaker, *side);
        applied.push(format!("{speaker}->{}", side.as_str()));
    }

    let basis = format!(
        "{} (mouth activity{}, conf {confidence:.2})",
        order
            .iter()
            .filter_map(|speaker| {
                let side = *map.get(speaker)?;
                let stats = evidence.get(speaker);
                let note = if side == Side::Unknown {
                    if stats.is_none_or(|stats| stats.observed == 0) {
                        " (no frames)"
                    } else {
                        " (low evidence)"
                    }
                } else {
                    ""
                };
                Some(format!("{speaker}->{}{note}", side.as_str()))
            })
            .collect::<Vec<_>>()
            .join(", "),
        if applied.is_empty() { "" } else { ", manual" },
    );
    SpeakerMap {
        side_map: map,
        confidence,
        basis,
        manual: manual.clone(),
    }
}

/// The side with the most speaking time inside `[start, end)`.
///
/// Returns `None` below [`CONFIDENCE_FLOOR`] or when the dominant speaker is
/// off screen / unknown, so the crop keeps its motion-based fallback.
pub fn dominant_side(turns: &[Turn], map: &SpeakerMap, start: f64, end: f64) -> Option<Side> {
    if map.confidence < CONFIDENCE_FLOOR {
        return None;
    }
    let mut totals: Vec<(&str, f64)> = Vec::new();
    for turn in turns {
        if !turn.start.is_finite() || !turn.end.is_finite() || turn.end <= turn.start {
            continue;
        }
        let overlap = turn.end.min(end) - turn.start.max(start);
        if overlap <= 0.0 {
            continue;
        }
        match totals
            .iter_mut()
            .find(|(speaker, _)| *speaker == turn.speaker)
        {
            Some((_, total)) => *total += overlap,
            None => totals.push((turn.speaker.as_str(), overlap)),
        }
    }
    let mut best: Option<(&str, f64)> = None;
    for (speaker, total) in totals {
        // Equal speaking time must not depend on the turns-file order; the
        // speaker id is a stable tie-break.
        let better = best.is_none_or(|(best_speaker, current)| {
            total > current || (total == current && speaker < best_speaker)
        });
        if better {
            best = Some((speaker, total));
        }
    }
    let (speaker, _) = best?;
    match map.side_map.get(speaker)? {
        Side::Left => Some(Side::Left),
        Side::Right => Some(Side::Right),
        _ => None,
    }
}

/// Parse repeated `SPEAKER=SIDE` pins.
pub fn parse_pins(values: &[String]) -> Result<BTreeMap<String, Side>, Error> {
    let mut pins = BTreeMap::new();
    for value in values {
        let Some((speaker, side)) = value.split_once('=') else {
            return Err(Error::Invalid(format!(
                "--speaker-pin expects SPEAKER=SIDE, got {value:?}"
            )));
        };
        let speaker = speaker.trim();
        if speaker.is_empty() {
            return Err(Error::Invalid(format!(
                "--speaker-pin expects a non-empty speaker, got {value:?}"
            )));
        }
        let side = side.trim();
        if side.eq_ignore_ascii_case("auto") {
            continue;
        }
        let Some(side) = Side::parse(side) else {
            return Err(Error::Invalid(format!(
                "--speaker-pin {speaker:?} expects left, right, off or auto, got {side:?}"
            )));
        };
        pins.insert(speaker.to_string(), side);
    }
    Ok(pins)
}

#[cfg(test)]
#[path = "speakers_tests.rs"]
mod tests;
