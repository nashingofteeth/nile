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

#[derive(Debug, Clone, Copy)]
struct Signal {
    t: f64,
    left: f64,
    right: f64,
}

#[derive(Debug, Clone)]
struct SpeakerStats {
    speaker: String,
    spoken: f64,
    votes: usize,
    lean: f64,
    activity: f64,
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

    // Prefer lower-face mouth motion when the sidecar provides it: the 5->68
    // mouth-aspect ratio produces false spikes on glasses/profile landmarks,
    // while pixel motion in the mouth/jaw ROI is direct evidence of speech.
    // Legacy rows without `mouth_motion` keep the MAR signal.
    let use_motion = frames.values().flatten().any(|frame| {
        frame
            .faces
            .iter()
            .any(|face| face.mouth_motion.is_some_and(|value| value.is_finite()))
    });
    // Per-frame side signal: the strongest face on each side, only where both
    // sides are visible. Averaging each side over a different set of frames
    // (dropouts from glasses or profile poses) biases the margin.
    let mut signals: Vec<Signal> = Vec::new();
    for rows in frames.values() {
        for frame in rows {
            let Some(t) = frame.t.filter(|t| t.is_finite()) else {
                continue;
            };
            let mut left: Option<f64> = None;
            let mut right: Option<f64> = None;
            for face in &frame.faces {
                let signal = if use_motion {
                    face.mouth_motion
                } else {
                    face.mar
                };
                let Some(value) = signal.filter(|value| value.is_finite()) else {
                    continue;
                };
                let Some(x) = face.x.filter(|value| value.is_finite()) else {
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

    // Per-side baseline and range: a talking mouth rises above its rest.
    let mut lefts: Vec<f64> = signals.iter().map(|signal| signal.left).collect();
    let mut rights: Vec<f64> = signals.iter().map(|signal| signal.right).collect();
    lefts.sort_by(f64::total_cmp);
    rights.sort_by(f64::total_cmp);
    let left_base = quantile(&lefts, 0.15, 0.0);
    let right_base = quantile(&rights, 0.15, 0.0);
    let left_range = (quantile(&lefts, 0.9, 1.0) - left_base).max(1e-3);
    let right_range = (quantile(&rights, 0.9, 1.0) - right_base).max(1e-3);

    // Mean baseline-normalized openness over a window; `None` when the window
    // has no sampled frames, so unobserved turns are not counted as zeros.
    let mean_norm = |left: bool, from: f64, to: f64| -> Option<f64> {
        let (base, range) = if left {
            (left_base, left_range)
        } else {
            (right_base, right_range)
        };
        let values: Vec<f64> = signals
            .iter()
            .filter(|signal| signal.t >= from - 0.5 && signal.t <= to + 0.5)
            .map(|signal| {
                let value = if left { signal.left } else { signal.right };
                ((value - base) / range).max(0.0)
            })
            .collect();
        (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
    };

    let mut per_speaker: Vec<SpeakerStats> = Vec::new();
    for speaker in &speakers {
        let mut sum_left = 0.0;
        let mut sum_right = 0.0;
        let mut votes = 0;
        let mut spoken = 0.0;
        for turn in turns.iter().filter(|turn| &turn.speaker == speaker) {
            spoken += turn.end - turn.start;
            if turn.end - turn.start < 1.0 {
                continue;
            }
            let (Some(left), Some(right)) = (
                mean_norm(true, turn.start, turn.end),
                mean_norm(false, turn.start, turn.end),
            ) else {
                continue;
            };
            sum_left += left;
            sum_right += right;
            votes += 1;
        }
        let left = if votes > 0 {
            sum_left / votes as f64
        } else {
            0.0
        };
        let right = if votes > 0 {
            sum_right / votes as f64
        } else {
            0.0
        };
        per_speaker.push(SpeakerStats {
            speaker: speaker.clone(),
            spoken,
            votes,
            lean: if votes > 0 { 4.0 * (left - right) } else { 0.0 },
            activity: left.max(right),
        });
    }
    if per_speaker.is_empty() {
        return SpeakerMap {
            side_map: BTreeMap::new(),
            confidence: 0.0,
            basis: "no speakers".into(),
            manual: manual.clone(),
        };
    }
    per_speaker.sort_by(|a, b| b.spoken.total_cmp(&a.spoken));

    let is_off =
        |stats: &SpeakerStats| stats.votes > 0 && stats.activity < OFFSCREEN_ACTIVITY_FLOOR;
    let is_unknown = |stats: &SpeakerStats| stats.votes == 0;
    let on_screen: Vec<&SpeakerStats> = per_speaker
        .iter()
        .filter(|stats| !is_off(stats) && !is_unknown(stats))
        .collect();
    let mut map: BTreeMap<String, Side> = BTreeMap::new();
    let mut order: Vec<String> = Vec::new();
    if on_screen.len() == 1 {
        assign(
            &mut map,
            &mut order,
            &on_screen[0].speaker,
            if on_screen[0].lean >= 0.0 {
                Side::Left
            } else {
                Side::Right
            },
        );
    } else if on_screen.len() > 1 {
        // Orient by the dominant on-screen speaker; the other main speaker is
        // the other person, so it takes the opposite seat (one-to-one).
        let dominant = on_screen[0];
        let dominant_side = if dominant.lean >= 0.0 {
            Side::Left
        } else {
            Side::Right
        };
        assign(&mut map, &mut order, &dominant.speaker, dominant_side);
        let other_side = if dominant_side == Side::Left {
            Side::Right
        } else {
            Side::Left
        };
        for stats in &on_screen[1..] {
            assign(
                &mut map,
                &mut order,
                &stats.speaker,
                if stats.spoken >= dominant.spoken * 0.1 {
                    other_side
                } else if stats.lean >= 0.0 {
                    Side::Left
                } else {
                    Side::Right
                },
            );
        }
    }
    for stats in &per_speaker {
        if is_off(stats) {
            assign(&mut map, &mut order, &stats.speaker, Side::Off);
        } else if is_unknown(stats) {
            assign(&mut map, &mut order, &stats.speaker, Side::Unknown);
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

    let confidence = if on_screen.len() == 1 {
        (on_screen[0].lean.abs() * 3.0).min(1.0)
    } else if on_screen.len() > 1 {
        ((on_screen[0].lean - on_screen[1].lean).abs() * 3.0).min(1.0)
    } else {
        0.0
    };
    let basis = format!(
        "{} (mouth activity, one-to-one{}, conf {confidence:.2})",
        order
            .iter()
            .filter_map(|speaker| map.get(speaker).map(|side| (speaker, side)))
            .map(|(speaker, side)| format!(
                "{speaker}->{}{}",
                side.as_str(),
                if *side == Side::Unknown {
                    " (no frames)"
                } else {
                    ""
                }
            ))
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
mod tests {
    use super::*;
    use crate::frames::{Face, Frame};

    fn mar_frame(t: f64, left: f64, right: f64) -> Frame {
        Frame {
            t: Some(t),
            faces: vec![
                Face {
                    x: Some(0.3),
                    mar: Some(left),
                    ..Face::default()
                },
                Face {
                    x: Some(0.7),
                    mar: Some(right),
                    ..Face::default()
                },
            ],
            ..Frame::default()
        }
    }

    fn frames(rows: Vec<Frame>) -> FrameSet {
        let mut set = FrameSet::new();
        set.insert(1, rows);
        set
    }

    fn turn(start: f64, end: f64, speaker: &str) -> Turn {
        Turn {
            start,
            end,
            speaker: speaker.into(),
        }
    }

    #[test]
    fn a_talking_left_mouth_maps_the_speaker_left() {
        let rows = (0..8)
            .map(|i| mar_frame(i as f64, if i % 2 == 0 { 0.05 } else { 0.30 }, 0.05))
            .collect();
        let map = speaker_side_map(
            &[turn(0.0, 8.0, "speaker_0")],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Left);
        assert!(map.confidence >= CONFIDENCE_FLOOR, "{}", map.confidence);
    }

    #[test]
    fn a_higher_baseline_does_not_flip_the_result() {
        // The right face rests much higher but barely moves; the left mouth
        // oscillates during the turn, so activity (not raw MAR) decides.
        let rows = (0..40)
            .map(|i| {
                let t = i as f64 * 0.25;
                let talking = (4.0..=12.0).contains(&t);
                mar_frame(
                    t,
                    if talking {
                        0.05 + (i % 2) as f64 * 0.15
                    } else {
                        0.03
                    },
                    0.20 + (i % 2) as f64 * 0.005,
                )
            })
            .collect();
        let map = speaker_side_map(
            &[turn(4.0, 12.0, "speaker_0")],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Left);
    }

    #[test]
    fn unobserved_turns_do_not_dilute_confidence() {
        let rows = (0..40)
            .map(|i| {
                let t = i as f64 * 0.25;
                let talking = (4.0..=6.0).contains(&t);
                mar_frame(t, if talking { 0.28 } else { 0.03 }, 0.05)
            })
            .collect();
        let mut turns: Vec<Turn> = (0..30)
            .map(|i| {
                turn(
                    1000.0 + i as f64 * 5.0,
                    1003.0 + i as f64 * 5.0,
                    "speaker_0",
                )
            })
            .collect();
        turns.push(turn(4.0, 6.0, "speaker_0"));
        let map = speaker_side_map(&turns, &frames(rows), &BTreeMap::new());
        assert_eq!(map.side_map["speaker_0"], Side::Left);
        assert!(map.confidence >= CONFIDENCE_FLOOR, "{}", map.confidence);
    }

    #[test]
    fn no_mouth_motion_is_off_screen_not_a_seat() {
        let rows = (0..80)
            .map(|i| {
                let t = i as f64 * 0.25;
                let talking = t <= 8.0;
                mar_frame(t, if talking && i % 2 == 0 { 0.30 } else { 0.05 }, 0.05)
            })
            .collect();
        let map = speaker_side_map(
            &[turn(0.0, 8.0, "speaker_0"), turn(10.0, 18.0, "speaker_1")],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Left);
        assert_eq!(map.side_map["speaker_1"], Side::Off);
    }

    #[test]
    fn an_off_screen_dominant_does_not_consume_a_seat() {
        let rows = (0..120)
            .map(|i| {
                let t = i as f64 * 0.25;
                let left = (14.0..=20.0).contains(&t);
                let right = (22.0..=28.0).contains(&t);
                mar_frame(
                    t,
                    if left && i % 2 == 0 { 0.30 } else { 0.05 },
                    if right && i % 2 == 0 { 0.30 } else { 0.05 },
                )
            })
            .collect();
        let map = speaker_side_map(
            &[
                turn(0.0, 12.0, "speaker_0"),
                turn(14.0, 20.0, "speaker_1"),
                turn(22.0, 28.0, "speaker_2"),
            ],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Off);
        let seats: BTreeMap<Side, ()> = [map.side_map["speaker_1"], map.side_map["speaker_2"]]
            .into_iter()
            .map(|side| (side, ()))
            .collect();
        assert!(seats.contains_key(&Side::Left) && seats.contains_key(&Side::Right));
        assert!(
            map.basis.starts_with("speaker_1->"),
            "assignment order follows speaking order: {}",
            map.basis
        );
    }

    #[test]
    fn a_full_manual_map_is_trusted_and_a_partial_pin_keeps_auto_confidence() {
        let rows: Vec<Frame> = (0..40)
            .map(|i| {
                mar_frame(
                    i as f64 * 0.25,
                    if i % 2 == 0 { 0.05 } else { 0.3 },
                    if i % 2 == 0 { 0.05 } else { 0.3 },
                )
            })
            .collect();
        let turns = [turn(0.0, 5.0, "speaker_0"), turn(5.0, 10.0, "speaker_1")];
        let auto = speaker_side_map(&turns, &frames(rows.clone()), &BTreeMap::new());
        assert!(auto.confidence < CONFIDENCE_FLOOR, "{}", auto.confidence);

        let mut partial_pins = BTreeMap::new();
        partial_pins.insert("speaker_0".to_string(), Side::Left);
        let partial = speaker_side_map(&turns, &frames(rows), &partial_pins);
        assert_eq!(partial.side_map["speaker_0"], Side::Left);
        assert_eq!(partial.confidence, auto.confidence);

        let mut full_pins = BTreeMap::new();
        full_pins.insert("speaker_0".to_string(), Side::Left);
        full_pins.insert("speaker_1".to_string(), Side::Right);
        let full = speaker_side_map(&turns, &frames(vec![]), &full_pins);
        assert_eq!(full.confidence, 1.0);
        assert_eq!(full.basis, "manual mapping");
        assert_eq!(full.side_map["speaker_1"], Side::Right);
    }

    #[test]
    fn mouth_motion_wins_even_when_mar_points_to_the_wrong_side() {
        let rows: Vec<Frame> = (0..60)
            .map(|i| {
                let t = i as f64 * 0.25;
                let talking = (4.0..=10.0).contains(&t);
                Frame {
                    t: Some(t),
                    faces: vec![
                        Face {
                            x: Some(0.3),
                            mar: Some(if talking { 0.02 } else { 0.10 }),
                            mouth_motion: Some(if talking { 12.0 } else { 0.5 }),
                            ..Face::default()
                        },
                        Face {
                            x: Some(0.7),
                            mar: Some(if talking { 0.30 } else { 0.02 }),
                            mouth_motion: Some(if talking { 0.4 } else { 0.5 }),
                            ..Face::default()
                        },
                    ],
                    ..Frame::default()
                }
            })
            .collect();
        let map = speaker_side_map(
            &[turn(4.0, 10.0, "speaker_0")],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Left);
        assert!(
            map.confidence >= CONFIDENCE_FLOOR,
            "motion contrast carries confidence: {}",
            map.confidence
        );
    }

    #[test]
    fn mouth_motion_maps_the_right_seat() {
        let rows: Vec<Frame> = (0..60)
            .map(|i| {
                let t = i as f64 * 0.25;
                let talking = (4.0..=10.0).contains(&t);
                Frame {
                    t: Some(t),
                    faces: vec![
                        Face {
                            x: Some(0.3),
                            mar: Some(if talking { 0.25 } else { 0.02 }),
                            mouth_motion: Some(if talking { 0.3 } else { 0.4 }),
                            ..Face::default()
                        },
                        Face {
                            x: Some(0.7),
                            mar: Some(if talking { 0.02 } else { 0.10 }),
                            mouth_motion: Some(if talking { 14.0 } else { 0.4 }),
                            ..Face::default()
                        },
                    ],
                    ..Frame::default()
                }
            })
            .collect();
        let map = speaker_side_map(
            &[turn(4.0, 10.0, "speaker_0")],
            &frames(rows),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_0"], Side::Right);
    }

    #[test]
    fn no_sampled_frames_is_unknown() {
        let map = speaker_side_map(
            &[turn(30.0, 40.0, "speaker_2")],
            &frames(vec![]),
            &BTreeMap::new(),
        );
        assert_eq!(map.side_map["speaker_2"], Side::Unknown);
        assert_eq!(map.confidence, 0.0);
    }

    #[test]
    fn dominant_side_uses_overlap_and_the_confidence_floor() {
        let mut pins = BTreeMap::new();
        pins.insert("speaker_0".to_string(), Side::Left);
        pins.insert("speaker_1".to_string(), Side::Right);
        let map = speaker_side_map(&[turn(0.0, 10.0, "speaker_0")], &frames(vec![]), &pins);
        assert_eq!(
            dominant_side(&[turn(0.0, 10.0, "speaker_0")], &map, 2.0, 4.0),
            Some(Side::Left)
        );
        let low = SpeakerMap {
            side_map: map.side_map.clone(),
            confidence: 0.4,
            basis: String::new(),
            manual: BTreeMap::new(),
        };
        assert_eq!(
            dominant_side(&[turn(0.0, 10.0, "speaker_0")], &low, 2.0, 4.0),
            None
        );
    }

    #[test]
    fn dominant_side_sums_speaking_time_per_speaker() {
        let mut pins = BTreeMap::new();
        pins.insert("speaker_0".to_string(), Side::Left);
        pins.insert("speaker_1".to_string(), Side::Right);
        let map = speaker_side_map(&[turn(0.0, 7.0, "speaker_0")], &frames(vec![]), &pins);
        // Two short speaker_0 turns total 4 s; one speaker_1 turn is 3 s.
        assert_eq!(
            dominant_side(
                &[
                    turn(0.0, 2.0, "speaker_0"),
                    turn(2.0, 4.0, "speaker_0"),
                    turn(4.0, 7.0, "speaker_1"),
                ],
                &map,
                0.0,
                7.0
            ),
            Some(Side::Left)
        );
    }

    #[test]
    fn pins_parse_and_reject_bad_values() {
        let pins = parse_pins(&[
            "speaker_0=left".into(),
            "speaker_1 = RIGHT ".into(),
            "speaker_2=auto".into(),
        ])
        .expect("pins");
        assert_eq!(pins["speaker_0"], Side::Left);
        assert_eq!(pins["speaker_1"], Side::Right);
        assert!(!pins.contains_key("speaker_2"));
        assert!(parse_pins(&["speaker_0".into()]).is_err());
        assert!(parse_pins(&["=left".into()]).is_err());
        assert!(parse_pins(&["speaker_0=sideways".into()]).is_err());
    }

    #[test]
    fn read_turns_accepts_an_array_or_jsonl() {
        let dir = tempfile::tempdir().expect("temp dir");
        let array = dir.path().join("array.json");
        std::fs::write(&array, r#"[{"start":0,"end":1,"speaker":"speaker_0"}]"#).expect("array");
        assert_eq!(
            read_turns(&array).expect("array turns"),
            vec![turn(0.0, 1.0, "speaker_0")]
        );
        let jsonl = dir.path().join("turns.jsonl");
        std::fs::write(
            &jsonl,
            "{\"start\":0,\"end\":1,\"speaker\":\"speaker_0\"}\n\n{\"start\":1,\"end\":2,\"speaker\":\"speaker_1\"}\n",
        )
        .expect("jsonl");
        assert_eq!(read_turns(&jsonl).expect("jsonl turns").len(), 2);
    }
}
