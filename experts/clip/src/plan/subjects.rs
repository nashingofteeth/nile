//! Show-level subject map: stable face seats and the work timeline.
//!
//! A host's seat is fixed for the recording, so deriving `left`/`right` (or a
//! single seat) from every sampled frame is steadier than one clip's sparse
//! faces. This ports clipgen's pure `seatsFromFrames` and `workAt`. Sampling
//! the ISO files and running the sidecar stay external: `clipgen subjects
//! --frames FILE` consumes the same per-frame CV rows as `verify`.

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::error::Error;
use crate::frames::{Frame, FrameSet};

/// Face seats closer than this merge into one cluster.
const TRACK_TOL: f64 = 0.12;
/// A cluster needs this share of all detections to be a stable seat.
const MIN_SHARE: f64 = 0.15;
/// A cluster wider than this is split into its two masses.
const MAX_SPAN: f64 = 0.25;
/// Two means closer than this are one seat, not two.
const MIN_SEAT_GAP: f64 = 0.15;

/// A camera's stable face seats.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Seats {
    /// One person in frame.
    Single {
        /// Seat centre 0..1.
        single: f64,
    },
    /// Two hosts, left to right.
    Pair {
        /// Left seat centre 0..1.
        left: f64,
        /// Right seat centre 0..1.
        right: f64,
    },
}

/// One vivid-work sample on a hands camera.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkSample {
    /// Recording part, when the media is split.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub part: Option<u32>,
    /// Source seconds.
    pub t: f64,
    /// Horizontal centre 0..1.
    pub x: f64,
    /// Vertical centre 0..1, when detected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
}

/// The show-level map written to `subjects.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subjects {
    /// Schema version.
    pub version: u32,
    /// Stable seats by camera.
    #[serde(default)]
    pub seats: BTreeMap<u32, Seats>,
    /// Work positions by hands camera, ascending by time.
    #[serde(default)]
    pub work: BTreeMap<u32, Vec<WorkSample>>,
    /// CV rows the map was derived from.
    #[serde(default)]
    pub samples: usize,
}

impl Default for Subjects {
    fn default() -> Self {
        Self {
            version: 1,
            seats: BTreeMap::new(),
            work: BTreeMap::new(),
            samples: 0,
        }
    }
}

fn mean(values: &[f64]) -> f64 {
    values.iter().sum::<f64>() / values.len() as f64
}

fn sse(values: &[f64]) -> f64 {
    let mu = mean(values);
    values.iter().map(|value| (value - mu).powi(2)).sum()
}

/// Split an oversized cluster at its variance-minimizing point.
///
/// Chained clustering merges distinct seats when transient detections bridge
/// them (a lean-in, a third detection). A gap split cannot recover a dense
/// bridge, so this is a 1-D 2-means step that separates the two masses even
/// with noise between them.
fn split(cluster: Vec<f64>) -> Vec<Vec<f64>> {
    if cluster.len() < 4 || cluster[cluster.len() - 1] - cluster[0] <= MAX_SPAN {
        return vec![cluster];
    }
    let mut best_k = None;
    let mut best_cost = f64::INFINITY;
    for k in 2..=cluster.len() - 2 {
        let cost = sse(&cluster[..k]) + sse(&cluster[k..]);
        if cost < best_cost {
            best_cost = cost;
            best_k = Some(k);
        }
    }
    // Unimodal: keeping the cluster is cheaper than cutting it.
    let Some(best_k) = best_k else {
        return vec![cluster];
    };
    if best_cost > sse(&cluster) * 0.99 {
        return vec![cluster];
    }
    let left = cluster[..best_k].to_vec();
    let right = cluster[best_k..].to_vec();
    if (mean(&left) - mean(&right)).abs() < MIN_SEAT_GAP {
        return vec![cluster];
    }
    let mut parts = split(left);
    parts.extend(split(right));
    parts
}

/// Stable face seats from sparse show samples.
pub fn seats_from_frames(frames: &[Frame]) -> Option<Seats> {
    let frames_with_faces = frames
        .iter()
        .filter(|frame| {
            frame
                .faces
                .iter()
                .any(|face| face.x.is_some_and(f64::is_finite))
        })
        .count();
    if frames_with_faces < 3 {
        return None;
    }
    let mut xs: Vec<f64> = frames
        .iter()
        .flat_map(|frame| frame.faces.iter())
        .filter_map(|face| face.x)
        .filter(|x| x.is_finite())
        .collect();
    if xs.is_empty() {
        return None;
    }
    xs.sort_by(f64::total_cmp);
    let total = xs.len();
    let mut clusters: Vec<Vec<f64>> = Vec::new();
    for x in xs {
        match clusters.last_mut() {
            Some(cluster) if x - cluster[cluster.len() - 1] <= TRACK_TOL => cluster.push(x),
            _ => clusters.push(vec![x]),
        }
    }
    let parts: Vec<Vec<f64>> = clusters.into_iter().flat_map(split).collect();
    let floor = (total as f64 * MIN_SHARE).max(3.0);
    let mut stable: Vec<f64> = parts
        .iter()
        .filter(|cluster| cluster.len() as f64 >= floor)
        .map(|cluster| mean(cluster))
        .collect();
    if stable.is_empty() {
        return None;
    }
    stable.sort_by(f64::total_cmp);
    if stable.len() == 1 {
        Some(Seats::Single { single: stable[0] })
    } else {
        Some(Seats::Pair {
            left: stable[0],
            right: stable[stable.len() - 1],
        })
    }
}

/// Nearest vivid-work x for `(cam, part, t)` within `max_dist` seconds.
pub fn work_at(
    subjects: &Subjects,
    cam: u32,
    part: Option<u32>,
    t: f64,
    max_dist: f64,
) -> Option<f64> {
    let list = subjects.work.get(&cam)?;
    let mut best = None;
    let mut best_distance = max_dist;
    for sample in list {
        if sample.part != part {
            continue;
        }
        let distance = (sample.t - t).abs();
        if distance < best_distance {
            best = Some(sample.x);
            best_distance = distance;
        }
    }
    best
}

/// Build the show map from per-frame CV rows.
///
/// Seats come from every sampled camera's face rows (the face camera and the
/// hands cameras, as in clipgen); the work timeline comes from the hands
/// cameras (`vivid` only). The face camera is not tracked for work even when
/// it appears in the hands list.
pub fn subjects_from_frames(frames: &FrameSet, face_cam: u32, hands: [u32; 2]) -> Subjects {
    let mut subjects = Subjects::default();
    let cams: std::collections::BTreeSet<u32> = std::iter::once(face_cam).chain(hands).collect();
    for cam in &cams {
        if let Some(seat) = frames.get(cam).and_then(|rows| seats_from_frames(rows)) {
            subjects.seats.insert(*cam, seat);
        }
    }
    for cam in hands {
        if cam == face_cam {
            continue;
        }
        let Some(rows) = frames.get(&cam) else {
            continue;
        };
        let mut work: Vec<WorkSample> = rows
            .iter()
            .filter_map(|frame| {
                let vivid = frame.vivid.as_ref()?;
                let x = vivid.x.filter(|x| x.is_finite())?;
                Some(WorkSample {
                    part: frame.part,
                    t: frame.t?,
                    x,
                    y: vivid.y.filter(|y| y.is_finite()),
                })
            })
            .collect();
        if work.is_empty() {
            continue;
        }
        work.sort_by(|left, right| left.t.total_cmp(&right.t));
        subjects.work.insert(cam, work);
    }
    subjects.samples = std::iter::once(face_cam)
        .chain(hands)
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .filter_map(|cam| frames.get(&cam))
        .map(Vec::len)
        .sum();
    subjects
}

/// Read a show-level map written by `clipgen subjects`.
pub fn read_subjects(path: &Path) -> Result<Subjects, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

/// Parse the `--hands` camera list.
pub fn parse_hands(value: &str) -> Result<[u32; 2], Error> {
    let hands: Vec<u32> = value
        .split(',')
        .map(|item| item.trim().parse::<u32>())
        .collect::<Result<_, _>>()
        .map_err(|_| Error::Invalid("--hands expects two whole camera numbers".into()))?;
    if hands.len() != 2 || hands[0] == 0 || hands[1] == 0 || hands[0] == hands[1] {
        return Err(Error::Invalid(
            "--hands expects two distinct non-zero cameras".into(),
        ));
    }
    Ok([hands[0], hands[1]])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frames::{Face, Point};

    fn frame(t: f64, xs: &[f64]) -> Frame {
        Frame {
            t: Some(t),
            faces: xs
                .iter()
                .map(|x| Face {
                    x: Some(*x),
                    ..Face::default()
                })
                .collect(),
            ..Frame::default()
        }
    }

    #[test]
    fn sparse_faces_become_left_and_right_seats() {
        let frames: Vec<Frame> = (0..30)
            .map(|i| frame(i as f64, &[0.35 + (i % 3) as f64 * 0.01, 0.72]))
            .collect();
        let seats = seats_from_frames(&frames).expect("seats");
        let Seats::Pair { left, right } = seats else {
            panic!("expected two seats");
        };
        assert!((left - 0.36).abs() < 0.01, "left {left}");
        assert!((right - 0.72).abs() < 0.01, "right {right}");
    }

    #[test]
    fn two_samples_are_not_a_seat() {
        assert_eq!(
            seats_from_frames(&[frame(0.0, &[0.35]), frame(1.0, &[0.7])]),
            None
        );
        // Two frames with two detections each is still two samples, not four.
        assert_eq!(
            seats_from_frames(&[frame(0.0, &[0.5, 0.5]), frame(1.0, &[0.5, 0.5])]),
            None
        );
    }

    #[test]
    fn one_person_is_a_single_seat() {
        let frames: Vec<Frame> = (0..10).map(|i| frame(i as f64, &[0.5])).collect();
        assert_eq!(
            seats_from_frames(&frames),
            Some(Seats::Single { single: 0.5 })
        );
    }

    #[test]
    fn a_bridged_pair_splits_at_the_two_masses() {
        // The transients reach 0.68, within TRACK_TOL of the right seat, so the
        // chain is one cluster and only the variance split recovers the pair.
        let mut frames = Vec::new();
        for i in 0..30 {
            let mut xs = vec![0.35 + (i % 3) as f64 * 0.01, 0.72 - (i % 2) as f64 * 0.01];
            if i % 5 == 0 {
                xs.push(0.44 + (i % 7) as f64 * 0.04);
            }
            frames.push(frame(i as f64, &xs));
        }
        let Seats::Pair { left, right } = seats_from_frames(&frames).expect("seats") else {
            panic!("expected two seats");
        };
        assert!((left - 0.3662499999999999).abs() < 1e-12, "left {left}");
        assert!((right - 0.7038235294117646).abs() < 1e-12, "right {right}");
    }

    #[test]
    fn a_dense_bridge_still_recovers_two_seats() {
        let mut frames = Vec::new();
        for i in 0..40 {
            let mut xs = vec![0.35 + (i % 3) as f64 * 0.015, 0.70 + (i % 2) as f64 * 0.02];
            if i % 2 == 0 {
                xs.push(0.40 + (i % 7) as f64 * 0.04);
            }
            frames.push(frame(i as f64, &xs));
        }
        let Seats::Pair { left, right } = seats_from_frames(&frames).expect("seats") else {
            panic!("expected two seats");
        };
        // Reference values from clipgen's seatsFromFrames.
        assert!((left - 0.3866346153846157).abs() < 1e-12, "left {left}");
        assert!((right - 0.691666666666666).abs() < 1e-12, "right {right}");
    }

    #[test]
    fn work_lookup_is_part_scoped_and_distance_bounded() {
        let mut subjects = Subjects::default();
        subjects.work.insert(
            3,
            vec![
                WorkSample {
                    part: Some(4),
                    t: 100.0,
                    x: 0.4,
                    y: None,
                },
                WorkSample {
                    part: Some(4),
                    t: 160.0,
                    x: 0.6,
                    y: None,
                },
                WorkSample {
                    part: Some(3),
                    t: 120.0,
                    x: 0.9,
                    y: None,
                },
            ],
        );
        assert_eq!(work_at(&subjects, 3, Some(4), 110.0, 120.0), Some(0.4));
        assert_eq!(work_at(&subjects, 3, Some(3), 110.0, 120.0), Some(0.9));
        assert_eq!(work_at(&subjects, 3, Some(4), 400.0, 20.0), None);
        assert_eq!(work_at(&subjects, 9, Some(4), 110.0, 120.0), None);
    }

    #[test]
    fn the_map_takes_seats_from_the_face_cam_and_work_from_hands() {
        let mut frames = FrameSet::new();
        frames.insert(1, (0..5).map(|i| frame(i as f64, &[0.35, 0.7])).collect());
        let mut hands = Frame {
            t: Some(4.0),
            vivid: Some(Point {
                x: Some(0.8),
                y: Some(0.6),
                frac: Some(0.1),
            }),
            ..Frame::default()
        };
        hands.part = Some(2);
        frames.insert(2, vec![hands]);
        let subjects = subjects_from_frames(&frames, 1, [2, 3]);
        assert!(subjects.seats.contains_key(&1));
        assert_eq!(
            subjects.work.get(&2).map(Vec::as_slice),
            Some(
                [WorkSample {
                    part: Some(2),
                    t: 4.0,
                    x: 0.8,
                    y: Some(0.6),
                }]
                .as_slice()
            )
        );
        assert!(!subjects.work.contains_key(&3));
        assert_eq!(subjects.samples, 6);
    }

    #[test]
    fn seats_come_from_every_sampled_camera() {
        let mut frames = FrameSet::new();
        frames.insert(1, (0..5).map(|i| frame(i as f64, &[0.35, 0.7])).collect());
        frames.insert(
            2,
            (0..4)
                .map(|i| {
                    let mut row = frame(i as f64, &[0.45]);
                    row.vivid = Some(Point {
                        x: Some(0.45),
                        ..Point::default()
                    });
                    row
                })
                .collect(),
        );
        let subjects = subjects_from_frames(&frames, 1, [2, 3]);
        assert!(subjects.seats.contains_key(&1));
        assert!(
            subjects.seats.contains_key(&2),
            "a hands cam can carry faces"
        );
    }

    #[test]
    fn a_face_cam_in_the_hands_list_is_not_tracked_for_work() {
        let mut frames = FrameSet::new();
        frames.insert(
            1,
            vec![Frame {
                t: Some(0.0),
                vivid: Some(Point {
                    x: Some(0.5),
                    ..Point::default()
                }),
                ..Frame::default()
            }],
        );
        let subjects = subjects_from_frames(&frames, 1, [1, 2]);
        assert!(subjects.work.is_empty());
        assert_eq!(subjects.samples, 1, "the face cam is counted once");
    }
}
