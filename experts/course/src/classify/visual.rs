//! Pure scoring and window selection for the targeted visual check.
//!
//! Sparse CV can honestly answer whether the picture is live (not black, not
//! frozen) on the cameras that matter and whether the presenter is on the face
//! cam. It cannot judge craft detail; that is a contact-sheet check. Windows
//! prefer shown steps, then demos, one per shoot where possible.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::excerpts::to_fixed;
use crate::merge::shoot_cmp;

/// Optical-flow magnitude floor for a moving work cam.
pub const MOTION_MIN: f64 = 50_000.0;

/// One sampled frame's metrics.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameSample {
    /// Camera number (1 = face).
    #[serde(default)]
    pub cam: Option<f64>,
    /// Mean luma.
    #[serde(default)]
    pub luma: Option<f64>,
    /// Detected faces.
    #[serde(default)]
    pub faces: Vec<FaceBox>,
    /// Optical-flow activity; `null`/missing means no predecessor flow.
    #[serde(default)]
    pub activity: Option<Activity>,
    /// Whether the sidecar could run a face detector (`None` = not reported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub faces_available: Option<bool>,
    /// Whether the sidecar could measure mouth openness (`None` = not reported).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mouth_available: Option<bool>,
}

impl FrameSample {
    /// Parse one sampled row leniently: a null/malformed row is dropped, and
    /// missing/null faces or activity are empty rather than fatal.
    pub fn from_json(value: &serde_json::Value) -> Option<Self> {
        let object = value.as_object()?;
        let faces = object
            .get("faces")
            .and_then(serde_json::Value::as_array)
            .map(|faces| {
                faces
                    .iter()
                    .filter_map(|face| {
                        let object = face.as_object()?;
                        let x = object
                            .get("x")
                            .and_then(serde_json::Value::as_f64)
                            .filter(|x| x.is_finite())?;
                        Some(FaceBox {
                            x: Some(x),
                            yaw: object.get("yaw").and_then(number).filter(|v| v.is_finite()),
                            mar: object.get("mar").and_then(number).filter(|v| v.is_finite()),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();
        let activity = object.get("activity").and_then(|activity| {
            (!activity.is_null()).then(|| Activity {
                mag: activity
                    .as_object()
                    .and_then(|activity| activity.get("mag"))
                    .and_then(number)
                    .filter(|mag| mag.is_finite()),
            })
        });
        Some(Self {
            cam: object
                .get("cam")
                .and_then(serde_json::Value::as_f64)
                .filter(|cam| cam.is_finite()),
            luma: object
                .get("luma")
                .and_then(serde_json::Value::as_f64)
                .filter(|luma| luma.is_finite()),
            faces,
            activity,
            faces_available: object
                .get("facesAvailable")
                .or_else(|| object.get("faces_available"))
                .and_then(serde_json::Value::as_bool),
            mouth_available: object
                .get("mouthAvailable")
                .or_else(|| object.get("mouth_available"))
                .and_then(serde_json::Value::as_bool),
        })
    }
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
}

/// One face box.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FaceBox {
    /// Horizontal position, when detected.
    #[serde(default)]
    pub x: Option<f64>,
    /// Gaze yaw (large = looking off camera), when measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub yaw: Option<f64>,
    /// Mouth-aspect ratio, when the landmark model was available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mar: Option<f64>,
}

/// Optical-flow magnitude.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Activity {
    /// Summed magnitude.
    #[serde(default)]
    pub mag: Option<f64>,
}

/// Per-camera counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CamScore {
    /// Frames from this camera.
    pub frames: usize,
    /// Black frames.
    pub black: usize,
    /// Moving frames.
    pub moving: usize,
    /// Frames with flow data.
    pub flow: usize,
    /// Frames with a face.
    pub faces: usize,
}

/// Visual verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualVerdict {
    /// Live picture.
    Live,
    /// Frozen work cams.
    Static,
    /// Black work cams.
    Unusable,
    /// No frames sampled.
    Unknown,
}

/// The scored evidence for one item.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceScore {
    /// Verdict.
    pub verdict: VisualVerdict,
    /// Share of live work-cam frames.
    pub live_share: f64,
    /// Share of moving work-cam frames with flow.
    pub motion_share: f64,
    /// Share of black frames across all cams.
    pub black_share: f64,
    /// Share of face-cam frames with a face (`None` = detector unavailable).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub face_share: Option<f64>,
    /// Whether a face detector was available (`false` = the share is unknown).
    #[serde(default = "faces_available_default")]
    pub faces_available: bool,
    /// Per-camera counts.
    pub cams: BTreeMap<String, CamScore>,
    /// Human notes.
    pub notes: Vec<String>,
}

fn faces_available_default() -> bool {
    true
}

/// Scoring options.
#[derive(Debug, Clone, Copy)]
pub struct ScoreOptions {
    /// Face camera.
    pub face_cam: f64,
    /// Work cameras.
    pub work_cams: [f64; 2],
    /// Minimum live luma.
    pub min_luma: f64,
    /// Minimum motion magnitude.
    pub motion_min: f64,
}

impl Default for ScoreOptions {
    fn default() -> Self {
        Self {
            face_cam: 1.0,
            work_cams: [2.0, 3.0],
            min_luma: 40.0,
            motion_min: MOTION_MIN,
        }
    }
}

/// Score sampled frames.
pub fn score_evidence(frames: &[FrameSample], options: ScoreOptions) -> EvidenceScore {
    let rows: Vec<&FrameSample> = frames
        .iter()
        .filter(|frame| frame.cam.is_some_and(f64::is_finite))
        .collect();
    if rows.is_empty() {
        return EvidenceScore {
            verdict: VisualVerdict::Unknown,
            live_share: 0.0,
            motion_share: 0.0,
            black_share: 0.0,
            face_share: None,
            faces_available: true,
            cams: BTreeMap::new(),
            notes: vec!["no frames sampled".into()],
        };
    }
    // The sidecar sets the flag on every row; a custom sidecar that does not
    // report it keeps the old "faces were checked" reading.
    let faces_available = !rows
        .iter()
        .any(|frame| frame.faces_available == Some(false));
    let is_black = |frame: &FrameSample| {
        !frame
            .luma
            .is_some_and(|luma| luma.is_finite() && luma >= options.min_luma)
    };
    let has_flow = |frame: &FrameSample| frame.activity.is_some();
    let moving = |frame: &FrameSample| {
        frame
            .activity
            .as_ref()
            .and_then(|activity| activity.mag)
            .is_some_and(|mag| mag >= options.motion_min)
    };
    let mut by_cam: BTreeMap<String, CamScore> = BTreeMap::new();
    for frame in &rows {
        let cam = frame.cam.unwrap_or_default();
        let entry = by_cam.entry(format!("{cam}")).or_default();
        entry.frames += 1;
        if is_black(frame) {
            entry.black += 1;
        }
        if has_flow(frame) {
            entry.flow += 1;
            if moving(frame) {
                entry.moving += 1;
            }
        }
        if frame
            .faces
            .iter()
            .any(|face| face.x.is_some_and(f64::is_finite))
        {
            entry.faces += 1;
        }
    }
    let work: Vec<&FrameSample> = rows
        .iter()
        .copied()
        .filter(|frame| {
            frame
                .cam
                .is_some_and(|cam| options.work_cams.contains(&cam))
        })
        .collect();
    let work_flow: Vec<&FrameSample> = work
        .iter()
        .copied()
        .filter(|frame| has_flow(frame))
        .collect();
    let black = rows.iter().filter(|frame| is_black(frame)).count();
    let face: Vec<&FrameSample> = rows
        .iter()
        .copied()
        .filter(|frame| frame.cam == Some(options.face_cam))
        .collect();
    let faces = face
        .iter()
        .filter(|frame| {
            frame
                .faces
                .iter()
                .any(|face| face.x.is_some_and(f64::is_finite))
        })
        .count();
    let motion_share = if work_flow.is_empty() {
        0.0
    } else {
        work_flow.iter().filter(|frame| moving(frame)).count() as f64 / work_flow.len() as f64
    };
    let live_share = if work.is_empty() {
        0.0
    } else {
        work.iter().filter(|frame| !is_black(frame)).count() as f64 / work.len() as f64
    };
    let black_share = black as f64 / rows.len() as f64;
    let face_share = if !faces_available {
        None
    } else if face.is_empty() {
        Some(0.0)
    } else {
        Some(faces as f64 / face.len() as f64)
    };
    let verdict = if black_share > 0.9 || (!work.is_empty() && live_share < 0.5) {
        VisualVerdict::Unusable
    } else if work_flow.len() >= 3 && motion_share < 0.1 {
        VisualVerdict::Static
    } else {
        VisualVerdict::Live
    };
    let mut notes = Vec::new();
    if !work.is_empty() {
        notes.push(format!(
            "work cams live in {}/{} frame(s), moving in {}/{}",
            work.len() - work.iter().filter(|frame| is_black(frame)).count(),
            work.len(),
            work_flow.iter().filter(|frame| moving(frame)).count(),
            work_flow.len()
        ));
    }
    if !faces_available {
        notes.push("face detection unavailable (install OpenCV or pass --face-model)".into());
    } else if !face.is_empty() {
        notes.push(format!(
            "face on CAM{} in {}/{} frame(s)",
            options.face_cam,
            faces,
            face.len()
        ));
    }
    match verdict {
        VisualVerdict::Unusable => notes.push("picture is black on the work cams".into()),
        VisualVerdict::Static => {
            notes.push("work cams are frozen (no motion between samples)".into())
        }
        _ => {}
    }
    notes.push("craft detail: check the contact sheet".into());
    EvidenceScore {
        verdict,
        live_share: round3(live_share),
        motion_share: round3(motion_share),
        black_share: round3(black_share),
        face_share: face_share.map(round3),
        faces_available,
        cams: by_cam,
        notes,
    }
}

/// One coverage step used for window selection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WindowStep {
    /// Step id.
    #[serde(default)]
    pub step: String,
    /// Step status.
    #[serde(default)]
    pub status: String,
    /// Shoot/group.
    #[serde(default)]
    pub shoot: Option<String>,
    /// Start seconds.
    #[serde(default)]
    pub start: Option<f64>,
    /// End seconds.
    #[serde(default)]
    pub end: Option<f64>,
}

/// One coverage hit used for window selection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WindowHit {
    /// Shoot/group.
    #[serde(default)]
    pub shoot: String,
    /// Start seconds.
    #[serde(default)]
    pub start: Option<f64>,
    /// End seconds.
    #[serde(default)]
    pub end: Option<f64>,
    /// Hit kind.
    #[serde(default)]
    pub kind: Option<String>,
    /// Confidence.
    #[serde(default)]
    pub confidence: Option<f64>,
}

/// One coverage item used for window selection.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WindowItem {
    /// Step verdicts.
    #[serde(default)]
    pub steps: Vec<WindowStep>,
    /// Transcript hits.
    #[serde(default)]
    pub hits: Vec<WindowHit>,
}

/// A candidate moment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowCandidate {
    /// Shoot/group.
    pub shoot: String,
    /// Start seconds.
    pub start: f64,
    /// End seconds.
    pub end: f64,
    /// `step`, `demo`, `teach`, `mention`, `flub` or `pickup-signal`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Step id for a shown step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
    /// Confidence.
    #[serde(default)]
    pub confidence: f64,
}

/// One selected sampling window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// Shoot/group.
    pub shoot: String,
    /// Start seconds.
    pub start: f64,
    /// End seconds.
    pub end: f64,
    /// Candidates inside the window.
    pub hits: Vec<WindowCandidate>,
}

/// Candidate evidence moments for one item: shown steps first, then hits.
pub fn window_candidates(item: &WindowItem) -> Vec<WindowCandidate> {
    let mut out: Vec<WindowCandidate> = item
        .steps
        .iter()
        .filter(|step| step.status == "shown")
        .filter(|step| step.shoot.is_some() && step.start.is_some_and(f64::is_finite))
        .map(|step| {
            let start = step.start.unwrap_or_default();
            WindowCandidate {
                shoot: step.shoot.clone().unwrap_or_default(),
                start,
                end: step
                    .end
                    .filter(|end| end.is_finite())
                    .unwrap_or(start + 10.0),
                kind: Some("step".into()),
                step: Some(step.step.clone()),
                confidence: 1.0,
            }
        })
        .collect();
    out.extend(item.hits.iter().map(|hit| WindowCandidate {
        shoot: hit.shoot.clone(),
        start: hit.start.unwrap_or(f64::NAN),
        end: hit.end.unwrap_or(f64::NAN),
        kind: hit.kind.clone(),
        step: None,
        confidence: hit.confidence.unwrap_or(0.5),
    }));
    out
}

/// Choose sampling windows: demonstrations first, one per shoot when possible.
pub fn choose_windows(
    candidates: &[WindowCandidate],
    durations: &BTreeMap<String, f64>,
    pad: f64,
    max: usize,
) -> Vec<Window> {
    let mut sorted: Vec<&WindowCandidate> = candidates
        .iter()
        .filter(|candidate| candidate.start.is_finite() && candidate.end.is_finite())
        .collect();
    sorted.sort_by(|a, b| {
        candidate_rank(b)
            .total_cmp(&candidate_rank(a))
            .then_with(|| a.start.total_cmp(&b.start))
    });
    let mut picked: Vec<&WindowCandidate> = Vec::new();
    for candidate in sorted {
        if picked.len() >= max {
            break;
        }
        let duplicate = picked.iter().any(|picked| {
            picked.shoot == candidate.shoot && (picked.start - candidate.start).abs() < 60.0
        });
        if !duplicate {
            picked.push(candidate);
        }
    }
    let mut windows: Vec<Window> = picked
        .into_iter()
        .map(|candidate| {
            let duration = durations.get(&candidate.shoot).copied();
            let start = (candidate.start - pad).max(0.0);
            let end = match duration {
                Some(duration) if duration != 0.0 => (candidate.end + pad).min(duration),
                _ => candidate.end + pad,
            };
            Window {
                shoot: candidate.shoot.clone(),
                start,
                end,
                hits: vec![candidate.clone()],
            }
        })
        .filter(|window| window.end > window.start + 1.0)
        .collect();
    windows.sort_by(|a, b| shoot_cmp(&a.shoot, &b.shoot).then_with(|| a.start.total_cmp(&b.start)));
    let mut merged: Vec<Window> = Vec::new();
    for window in windows {
        if let Some(previous) = merged.last_mut()
            && previous.shoot == window.shoot
            && window.start <= previous.end + 0.5
        {
            previous.end = previous.end.max(window.end);
            previous.hits.extend(window.hits);
        } else {
            merged.push(window);
        }
    }
    merged
}

/// Stable identity of a window set.
pub fn window_signature(windows: &[Window]) -> String {
    windows
        .iter()
        .map(|window| {
            format!(
                "{}@{}-{}",
                window.shoot,
                window.start.round() as i64,
                window.end.round() as i64
            )
        })
        .collect::<Vec<_>>()
        .join("|")
}

fn candidate_rank(candidate: &WindowCandidate) -> f64 {
    let kind = match candidate.kind.as_deref() {
        Some("step") => 5.0,
        Some("demo") => 4.0,
        Some("teach") => 3.0,
        Some("mention") => 2.0,
        Some("flub") => 1.0,
        Some("pickup-signal") => 0.0,
        _ => 1.0,
    };
    kind * 100.0
        + if candidate.confidence.is_finite() {
            candidate.confidence
        } else {
            0.5
        }
}

fn round3(value: f64) -> f64 {
    to_fixed(value, 3).parse().unwrap_or(value)
}

#[cfg(test)]
#[path = "visual_tests.rs"]
mod tests;
