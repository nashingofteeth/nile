//! Extract course sampling windows with `nile frames`, score them with the CV
//! sidecar, and apply the result to coverage.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::classify::{Classification, Visual, apply_visual};
use crate::cv::{CvOptions, run_cv};
use crate::error::CourseError;
use crate::visual::{
    ScoreOptions, VisualVerdict, Window, WindowItem, choose_windows, score_evidence,
    window_candidates, window_signature,
};

/// Source-material view of `course inventory`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VerifyInventory {
    /// Shoots in inventory order.
    #[serde(default)]
    pub shoots: Vec<VerifyShoot>,
}

/// One source shoot.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct VerifyShoot {
    /// Shoot id.
    #[serde(default)]
    pub shoot: String,
    /// Camera groups.
    #[serde(default)]
    pub cameras: Vec<VerifyCamera>,
}

/// One camera group.
#[derive(Debug, Clone, Deserialize)]
pub struct VerifyCamera {
    /// Camera number.
    #[serde(default)]
    pub number: u32,
    /// Ordered parts.
    #[serde(default)]
    pub parts: Vec<VerifyPart>,
}

/// One camera part.
#[derive(Debug, Clone, Deserialize)]
pub struct VerifyPart {
    /// Pool asset id.
    pub asset: u32,
    /// Start on the group clock.
    #[serde(with = "nle_core::time::rational_ser")]
    pub group_start: nle_core::Seconds,
    /// Start inside the asset file.
    #[serde(default, with = "nle_core::time::rational_ser")]
    pub file_start: nle_core::Seconds,
    /// Part length.
    #[serde(with = "nle_core::time::rational_ser")]
    pub duration: nle_core::Seconds,
    /// Probe facts, when the inventory carries them.
    #[serde(default)]
    pub asset_info: Option<crate::model::AssetInventory>,
}

impl VerifyInventory {
    /// Longest camera duration per shoot.
    pub fn durations(&self) -> BTreeMap<String, f64> {
        self.shoots
            .iter()
            .map(|shoot| {
                let duration = shoot
                    .cameras
                    .iter()
                    .flat_map(|camera| camera.parts.iter())
                    .map(|part| {
                        nle_core::secs_f64(&part.group_start) + nle_core::secs_f64(&part.duration)
                    })
                    .fold(0.0, f64::max);
                (shoot.shoot.clone(), duration)
            })
            .collect()
    }
}

/// Extract one source window into `out` as PPM frames named for the camera.
pub trait FrameExtractor {
    /// Run one extraction.
    fn extract(
        &mut self,
        asset: u32,
        start: f64,
        duration: f64,
        cam: u32,
        out: &Path,
    ) -> Result<(), CourseError>;
}

/// `nile frames` backend.
#[derive(Debug, Clone)]
pub struct NileFramesExtractor {
    /// `nile` binary.
    pub bin: PathBuf,
    /// `nile.json` path.
    pub project: PathBuf,
    /// Sampling rate.
    pub fps: String,
    /// Sample width.
    pub width: u32,
    /// Sample height.
    pub height: u32,
    counter: usize,
}

impl NileFramesExtractor {
    /// A new extractor.
    pub fn new(bin: PathBuf, project: PathBuf) -> Self {
        Self {
            bin,
            project,
            fps: "1/5".into(),
            width: 320,
            height: 180,
            counter: 0,
        }
    }
}

impl FrameExtractor for NileFramesExtractor {
    fn extract(
        &mut self,
        asset: u32,
        start: f64,
        duration: f64,
        cam: u32,
        out: &Path,
    ) -> Result<(), CourseError> {
        self.counter += 1;
        let temp = out.join(format!(".tmp-{cam}-{}", self.counter));
        let output = Command::new(&self.bin)
            .arg("frames")
            .arg("--project")
            .arg(&self.project)
            .arg("--asset")
            .arg(asset.to_string())
            .arg("--start")
            .arg(format!("{start:.6}"))
            .arg("--duration")
            .arg(format!("{duration:.6}"))
            .arg("--fps")
            .arg(&self.fps)
            .arg("--width")
            .arg(self.width.to_string())
            .arg("--height")
            .arg(self.height.to_string())
            .arg("--out")
            .arg(&temp)
            .output()
            .map_err(|error| {
                CourseError::Mining(format!("starting {}: {error}", self.bin.display()))
            })?;
        if !output.status.success() {
            let _ = std::fs::remove_dir_all(&temp);
            return Err(CourseError::Mining(format!(
                "nile frames exited {}: {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        let mut files: Vec<PathBuf> = std::fs::read_dir(&temp)
            .map_err(|error| CourseError::io(&temp, error))?
            .filter_map(Result::ok)
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|extension| extension == "ppm"))
            .collect();
        files.sort();
        for (index, file) in files.iter().enumerate() {
            let name = format!("cam{cam}_w{}_{index:04}.ppm", self.counter);
            std::fs::copy(file, out.join(name)).map_err(|error| CourseError::io(file, error))?;
        }
        let _ = std::fs::remove_dir_all(&temp);
        Ok(())
    }
}

/// One extraction or CV failure.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyFailure {
    /// Item id.
    pub item: String,
    /// Camera, when the failure is extraction.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub camera: Option<u32>,
    /// Error text.
    pub error: String,
}

/// One verify.json entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyEntry {
    /// Window signature.
    pub signature: String,
    /// Chosen windows.
    pub windows: Vec<Window>,
    /// Visual verdict.
    pub visual: Visual,
    /// Contact sheet, relative to the evidence root.
    #[serde(default)]
    pub sheet: Option<String>,
    /// Frames sampled.
    pub frames: usize,
    /// Sampling/score options used for this verdict.
    #[serde(default)]
    pub cache_key: String,
}

/// How to run verification.
#[derive(Debug, Clone)]
pub struct VerifyOptions {
    /// Evidence root.
    pub out: PathBuf,
    /// Window pad seconds.
    pub pad: f64,
    /// Max windows per item.
    pub max: usize,
    /// Cameras to extract (face + work).
    pub cameras: Vec<u32>,
    /// CV sidecar options.
    pub cv: CvOptions,
    /// Score options.
    pub score: ScoreOptions,
    /// Re-extract even when the verify signature matches.
    pub force: bool,
    /// Sampling/score options that also invalidate a cached visual.
    pub cache_key: String,
}

/// The verification result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VerifyOutcome {
    /// Updated coverage items.
    pub items: BTreeMap<String, serde_json::Value>,
    /// Verify document entries.
    pub verify: BTreeMap<String, VerifyEntry>,
    /// Status counts.
    pub counts: BTreeMap<String, usize>,
    /// Extraction/CV failures.
    pub errors: Vec<VerifyFailure>,
    /// Items reused from a matching verify signature.
    pub cached: usize,
}

/// Extract and score every coverage item with evidence.
pub fn run_verify(
    inventory: &VerifyInventory,
    coverage: &BTreeMap<String, serde_json::Value>,
    previous: &BTreeMap<String, VerifyEntry>,
    options: &VerifyOptions,
    extractor: &mut dyn FrameExtractor,
) -> Result<VerifyOutcome, CourseError> {
    let durations = inventory.durations();
    let mut items = coverage.clone();
    let mut verify = BTreeMap::new();
    let mut errors = Vec::new();
    let mut cached = 0;
    std::fs::create_dir_all(&options.out).map_err(|error| CourseError::io(&options.out, error))?;
    for (id, value) in coverage {
        let Some(dir) = item_dir(&options.out, id) else {
            errors.push(VerifyFailure {
                item: id.clone(),
                camera: None,
                error: "coverage id is not a single path component".into(),
            });
            continue;
        };
        let mut classification = match serde_json::from_value::<Classification>(value.clone()) {
            Ok(classification) => classification,
            Err(error) => {
                errors.push(VerifyFailure {
                    item: id.clone(),
                    camera: None,
                    error: format!("coverage item did not parse: {error}"),
                });
                continue;
            }
        };
        let Ok(item) = serde_json::from_value::<WindowItem>(value.clone()) else {
            continue;
        };
        let windows = choose_windows(
            &window_candidates(&item),
            &durations,
            options.pad,
            options.max,
        );
        if windows.is_empty() {
            continue;
        }
        let signature = window_signature(&windows);
        if !options.force
            && let Some(entry) = previous.get(id)
            && entry.signature == signature
            && entry.cache_key == options.cache_key
            && entry.frames > 0
            && entry
                .visual
                .verdict
                .as_deref()
                .is_some_and(|verdict| !verdict.is_empty() && verdict != "unknown")
        {
            let base = pre_visual(value, classification);
            let classification = apply_visual(base.clone(), Some(entry.visual.clone()));
            let mut updated = value.clone();
            if let (Some(object), serde_json::Value::Object(classified)) = (
                updated.as_object_mut(),
                serde_json::to_value(&classification).unwrap_or_default(),
            ) {
                object.extend(classified);
            }
            updated["visualStale"] = serde_json::Value::Bool(false);
            updated["preVisual"] = serde_json::json!({
                "status": base.status.as_str(),
                "flags": base.flags,
                "reasons": base.reasons,
            });
            let mut entry = entry.clone();
            if let Some(sheet) = &entry.sheet
                && options.out.join(sheet).exists()
            {
                updated["sheet"] = serde_json::Value::String(sheet.clone());
            } else {
                entry.sheet = None;
                if let Some(object) = updated.as_object_mut() {
                    object.remove("sheet");
                }
            }
            items.insert(id.clone(), updated);
            verify.insert(id.clone(), entry);
            cached += 1;
            continue;
        }
        if dir.exists() {
            std::fs::remove_dir_all(&dir).map_err(|error| CourseError::io(&dir, error))?;
        }
        std::fs::create_dir_all(&dir).map_err(|error| CourseError::io(&dir, error))?;
        let mut extracted = 0;
        let mut cameras_seen = BTreeSet::new();
        for window in &windows {
            for camera in options.cameras.iter().copied().collect::<BTreeSet<_>>() {
                for part in parts_for(inventory, &window.shoot, camera, window.start, window.end) {
                    // A camera group can carry its matching audio-only part;
                    // `nile frames` cannot sample it.
                    if part
                        .asset_info
                        .as_ref()
                        .is_some_and(|info| !info.has_video())
                    {
                        continue;
                    }
                    let group_start = nle_core::secs_f64(&part.group_start);
                    let file_start = nle_core::secs_f64(&part.file_start);
                    let group_offset = (window.start - group_start).max(0.0);
                    let start = file_start + group_offset;
                    let end = file_start
                        + (window.end - group_start).min(nle_core::secs_f64(&part.duration));
                    if end <= start {
                        continue;
                    }
                    match extractor.extract(part.asset, start, end - start, camera, &dir) {
                        Ok(()) => {
                            extracted += 1;
                            cameras_seen.insert(camera);
                        }
                        Err(error) => errors.push(VerifyFailure {
                            item: id.clone(),
                            camera: Some(camera),
                            error: error.to_string(),
                        }),
                    }
                }
            }
        }
        let has_work = options
            .score
            .work_cams
            .iter()
            .any(|cam| cameras_seen.contains(&(*cam as u32)));
        if extracted > 0 && !has_work {
            errors.push(VerifyFailure {
                item: id.clone(),
                camera: None,
                error: "no work-cam frames were extracted".into(),
            });
        }
        let sheet = dir.join("sheet.ppm");
        let (visual, frame_count, verified) = if extracted == 0 || !has_work {
            (unknown_visual("no work-cam frames sampled"), 0, false)
        } else {
            match run_cv(&dir, Some(&sheet), &options.cv) {
                Ok(frames) if !frames.is_empty() => (
                    visual_from(score_evidence(&frames, options.score)),
                    frames.len(),
                    true,
                ),
                Ok(_) => (unknown_visual("no frames sampled"), 0, false),
                Err(error) => {
                    errors.push(VerifyFailure {
                        item: id.clone(),
                        camera: None,
                        error: error.to_string(),
                    });
                    (unknown_visual(&format!("CV failed: {error}")), 0, false)
                }
            }
        };
        let sheet_rel = sheet.exists().then(|| format!("{id}/sheet.ppm"));
        let base = pre_visual(value, classification);
        classification = apply_visual(base.clone(), Some(visual.clone()));
        let mut updated = value.clone();
        if let (Some(object), serde_json::Value::Object(classified)) = (
            updated.as_object_mut(),
            serde_json::to_value(&classification).unwrap_or_default(),
        ) {
            object.extend(classified);
        }
        updated["visualStale"] = serde_json::Value::Bool(!verified);
        updated["preVisual"] = serde_json::json!({
            "status": base.status.as_str(),
            "flags": base.flags,
            "reasons": base.reasons,
        });
        if let Some(sheet) = &sheet_rel {
            updated["sheet"] = serde_json::Value::String(sheet.clone());
        } else if let Some(object) = updated.as_object_mut() {
            object.remove("sheet");
        }
        items.insert(id.clone(), updated);
        verify.insert(
            id.clone(),
            VerifyEntry {
                signature,
                windows,
                visual,
                sheet: sheet_rel,
                frames: frame_count,
                cache_key: options.cache_key.clone(),
            },
        );
    }
    let mut counts = BTreeMap::new();
    for value in items.values() {
        if let Some(status) = value.get("status").and_then(serde_json::Value::as_str) {
            *counts.entry(status.to_string()).or_insert(0) += 1;
        }
    }
    Ok(VerifyOutcome {
        items,
        verify,
        counts,
        errors,
        cached,
    })
}

fn item_dir(out: &Path, id: &str) -> Option<PathBuf> {
    if id.is_empty() || id == "." || id == ".." || id.contains('/') || id.contains('\\') {
        return None;
    }
    Some(out.join(id))
}

fn parts_for<'a>(
    inventory: &'a VerifyInventory,
    shoot: &str,
    camera: u32,
    start: f64,
    end: f64,
) -> Vec<&'a VerifyPart> {
    let Some(camera) = inventory
        .shoots
        .iter()
        .find(|entry| entry.shoot == shoot)
        .and_then(|shoot| shoot.cameras.iter().find(|entry| entry.number == camera))
    else {
        return Vec::new();
    };
    camera
        .parts
        .iter()
        .filter(|part| {
            let group_start = nle_core::secs_f64(&part.group_start);
            let group_end = group_start + nle_core::secs_f64(&part.duration);
            start < group_end - 1e-6 && end > group_start + 1e-6
        })
        .collect()
}

fn pre_visual(value: &serde_json::Value, mut classification: Classification) -> Classification {
    classification.visual = None;
    if let Some(pre) = value.get("preVisual") {
        if let Some(status) = pre
            .get("status")
            .cloned()
            .and_then(|status| serde_json::from_value(status).ok())
        {
            classification.status = status;
        }
        if let Some(flags) = pre.get("flags").and_then(serde_json::Value::as_array) {
            classification.flags = flags
                .iter()
                .filter_map(|flag| flag.as_str().map(str::to_string))
                .collect();
        }
        if let Some(reasons) = pre.get("reasons").and_then(serde_json::Value::as_array) {
            classification.reasons = reasons
                .iter()
                .filter_map(|reason| reason.as_str().map(str::to_string))
                .collect();
        }
    } else {
        if classification.status == crate::classify::ItemStatus::Unusable {
            let step_passed = classification
                .steps
                .as_ref()
                .is_some_and(|steps| !steps.is_empty())
                || classification.step_result.is_some();
            classification.status = if step_passed {
                classification.underlying
            } else if classification.clarity == crate::classify::Clarity::Contradictory
                || (classification.has_teach && !classification.has_clear_teach)
            {
                crate::classify::ItemStatus::UnclearDelivery
            } else {
                classification.underlying
            };
        }
        classification
            .flags
            .retain(|flag| flag != "unusable" && flag != "check-visual");
        classification.reasons.retain(|reason| {
            !reason.contains("black on the work cams")
                && !reason.contains("frozen in the sampled windows")
        });
    }
    classification
}

fn visual_from(score: crate::visual::EvidenceScore) -> Visual {
    let mut extra = BTreeMap::from([
        ("notes".into(), serde_json::json!(score.notes)),
        ("cams".into(), serde_json::json!(score.cams)),
    ]);
    if let Some(share) = score.face_share {
        extra.insert("faceShare".into(), serde_json::json!(share));
    }
    if !score.faces_available {
        extra.insert("facesAvailable".into(), serde_json::json!(false));
    }
    Visual {
        verdict: Some(
            match score.verdict {
                VisualVerdict::Live => "live",
                VisualVerdict::Static => "static",
                VisualVerdict::Unusable => "unusable",
                VisualVerdict::Unknown => "unknown",
            }
            .into(),
        ),
        live_share: Some(score.live_share),
        motion_share: Some(score.motion_share),
        black_share: Some(score.black_share),
        extra,
    }
}

fn unknown_visual(note: &str) -> Visual {
    Visual {
        verdict: Some("unknown".into()),
        extra: BTreeMap::from([("notes".into(), serde_json::json!([note]))]),
        ..Visual::default()
    }
}

#[cfg(test)]
#[path = "verify_run_tests.rs"]
mod tests;
