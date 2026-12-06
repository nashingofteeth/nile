//! The end-to-end `course verify` command.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{print_json, read_json, take, usage};

#[derive(Debug)]
pub(crate) struct VerifyArgs {
    project: PathBuf,
    inventory: PathBuf,
    coverage: PathBuf,
    verify: Option<PathBuf>,
    out: PathBuf,
    pad: f64,
    max: usize,
    nile: PathBuf,
    fps: String,
    width: u32,
    height: u32,
    cv: course_expert::CvOptions,
    score: course_expert::ScoreOptions,
    force: bool,
}

pub(crate) fn verify_args(args: &[String]) -> Result<VerifyArgs, CourseError> {
    let cv_defaults = course_expert::CvOptions::default();
    let score_defaults = course_expert::ScoreOptions::default();
    let mut project = None;
    let mut inventory = None;
    let mut coverage = None;
    let mut verify = None;
    let mut out = None;
    let mut force = false;
    let mut pad = 10.0;
    let mut max = 2;
    let mut nile = PathBuf::from("nile");
    let mut fps = "1/5".to_string();
    let mut width = 320;
    let mut height = 180;
    let mut python = cv_defaults.python;
    let mut script = cv_defaults.script;
    let mut face_model = cv_defaults.face_model;
    let mut cv_timeout = cv_defaults.timeout;
    let mut face_cam = score_defaults.face_cam;
    let mut work_cams = score_defaults.work_cams;
    let mut min_luma = score_defaults.min_luma;
    let mut motion_min = score_defaults.motion_min;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--nile-project")? {
            project = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--inventory")? {
            inventory = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--coverage")? {
            coverage = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--verify")? {
            verify = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--out")? {
            out = Some(PathBuf::from(value));
        } else if args[index] == "--force" {
            force = true;
            index += 1;
        } else if let Some(value) = take(args, &mut index, "--pad")? {
            pad = finite(&value, "--pad")?;
        } else if let Some(value) = take(args, &mut index, "--max")? {
            max = value
                .parse()
                .map_err(|_| usage(format!("--max expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--nile")? {
            nile = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--fps")? {
            fps = value;
        } else if let Some(value) = take(args, &mut index, "--width")? {
            width = value
                .parse()
                .map_err(|_| usage(format!("--width expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--height")? {
            height = value
                .parse()
                .map_err(|_| usage(format!("--height expects a number, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--python")? {
            python = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--script")? {
            script = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--face-model")? {
            face_model = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--timeout")? {
            cv_timeout = std::time::Duration::from_secs(
                value
                    .parse()
                    .map_err(|_| usage(format!("--timeout expects seconds, got {value:?}")))?,
            );
        } else if let Some(value) = take(args, &mut index, "--face-cam")? {
            face_cam = camera_number(&value, "--face-cam")?;
        } else if let Some(value) = take(args, &mut index, "--work-cams")? {
            let cams: Vec<f64> = value
                .split(',')
                .map(|cam| camera_number(cam, "--work-cams"))
                .collect::<Result<Vec<_>, _>>()?;
            if cams.len() != 2 {
                return Err(usage(format!(
                    "--work-cams expects two numbers, got {value:?}"
                )));
            }
            work_cams = [cams[0], cams[1]];
        } else if let Some(value) = take(args, &mut index, "--min-luma")? {
            min_luma = finite(&value, "--min-luma")?;
        } else if let Some(value) = take(args, &mut index, "--motion-min")? {
            motion_min = finite(&value, "--motion-min")?;
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(VerifyArgs {
        project: project.ok_or_else(|| usage("verify needs --nile-project FILE".into()))?,
        inventory: inventory.ok_or_else(|| usage("verify needs --inventory FILE".into()))?,
        coverage: coverage.ok_or_else(|| usage("verify needs --coverage FILE".into()))?,
        verify,
        out: out.ok_or_else(|| usage("verify needs --out DIR".into()))?,
        pad,
        max,
        nile,
        fps,
        width,
        height,
        cv: course_expert::CvOptions {
            python,
            script,
            cam: None,
            face_model,
            timeout: cv_timeout,
        },
        score: course_expert::ScoreOptions {
            face_cam,
            work_cams,
            min_luma,
            motion_min,
        },
        force,
    })
}

/// Cache key: sampling/score options plus the sidecar content and face model.
///
/// The script and model hashes change when their bytes change, so editing the
/// detector invalidates cached visuals even at the same path.
fn verify_cache_key(args: &VerifyArgs) -> String {
    let (model_path, model_hash) = match &args.cv.face_model {
        Some(path) => (path.display().to_string(), file_hash(path)),
        None => {
            // The sidecar auto-discovers this beside itself; hash it too so a
            // bundled model appearing later invalidates the cache.
            let default = args
                .cv
                .script
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("models")
                .join("face_detection_yunet_2023mar.onnx");
            (default.display().to_string(), file_hash(&default))
        }
    };
    let (landmark_path, landmark_hash) = landmark_model(args);
    format!(
        "pad={}|fps={}|{}x{}|face={}|work={},{}|luma={}|motion={}|python={}|script={}={}|model={}={}|landmark={}={}",
        args.pad,
        args.fps,
        args.width,
        args.height,
        args.score.face_cam,
        args.score.work_cams[0],
        args.score.work_cams[1],
        args.score.min_luma,
        args.score.motion_min,
        args.cv.python.display(),
        args.cv.script.display(),
        file_hash(&args.cv.script),
        model_path,
        model_hash,
        landmark_path,
        landmark_hash
    )
}

/// The landmark model the sidecar would discover, and its content hash.
fn landmark_model(args: &VerifyArgs) -> (String, String) {
    let script_default = args
        .cv
        .script
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("models")
        .join("face_landmarker_68.onnx");
    let path = match &args.cv.face_model {
        Some(face) => {
            let sibling = face
                .parent()
                .unwrap_or_else(|| std::path::Path::new("."))
                .join("face_landmarker_68.onnx");
            if sibling.exists() {
                sibling
            } else {
                script_default
            }
        }
        None => script_default,
    };
    (path.display().to_string(), file_hash(&path))
}

/// FNV-1a over a file's bytes; `missing` when it cannot be read.
fn file_hash(path: &std::path::Path) -> String {
    let Ok(bytes) = std::fs::read(path) else {
        return "missing".into();
    };
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{hash:016x}")
}

pub(crate) fn run_verify(args: &VerifyArgs) -> Result<(), CourseError> {
    let inventory: course_expert::VerifyInventory =
        serde_json::from_value(read_json(&args.inventory)?)
            .map_err(|error| CourseError::json(&args.inventory, error))?;
    let value = read_json(&args.coverage)?;
    let items_value = value.get("items").cloned().unwrap_or(value);
    let coverage = items_value
        .as_object()
        .ok_or_else(|| CourseError::Invalid("coverage must be a map of item id".into()))?
        .iter()
        .map(|(id, value)| (id.clone(), value.clone()))
        .collect();
    let previous: std::collections::BTreeMap<String, course_expert::VerifyEntry> =
        match &args.verify {
            Some(path) => {
                let value = read_json(path)?;
                let items = value
                    .get("verify")
                    .or_else(|| value.get("items"))
                    .cloned()
                    .unwrap_or(value);
                serde_json::from_value(items).map_err(|error| CourseError::json(path, error))?
            }
            None => std::collections::BTreeMap::new(),
        };
    let mut extractor =
        course_expert::NileFramesExtractor::new(args.nile.clone(), args.project.clone());
    extractor.fps = args.fps.clone();
    extractor.width = args.width;
    extractor.height = args.height;
    let mut cameras = vec![
        args.score.face_cam,
        args.score.work_cams[0],
        args.score.work_cams[1],
    ];
    cameras.sort_by(|a, b| a.total_cmp(b));
    cameras.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let cache_key = verify_cache_key(args);
    let outcome = course_expert::run_verify(
        &inventory,
        &coverage,
        &previous,
        &course_expert::VerifyOptions {
            out: args.out.clone(),
            pad: args.pad,
            max: args.max,
            cameras: cameras.iter().map(|cam| *cam as u32).collect(),
            cv: args.cv.clone(),
            score: args.score,
            force: args.force,
            cache_key,
        },
        &mut extractor,
    )?;
    print_json(&outcome)
}

fn finite(value: &str, flag: &str) -> Result<f64, CourseError> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| usage(format!("{flag} expects a finite number, got {value:?}")))
}

fn camera_number(value: &str, flag: &str) -> Result<f64, CourseError> {
    let number = finite(value, flag)?;
    if number < 0.0 || number.fract() != 0.0 {
        return Err(usage(format!(
            "{flag} expects a non-negative whole camera number, got {value:?}"
        )));
    }
    Ok(number)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(script: &std::path::Path, model: Option<&std::path::Path>) -> VerifyArgs {
        VerifyArgs {
            project: PathBuf::from("project.json"),
            inventory: PathBuf::from("inventory.json"),
            coverage: PathBuf::from("coverage.json"),
            verify: None,
            out: PathBuf::from("out"),
            pad: 10.0,
            max: 2,
            nile: PathBuf::from("nile"),
            fps: "1/5".into(),
            width: 320,
            height: 180,
            cv: course_expert::CvOptions {
                script: script.to_path_buf(),
                face_model: model.map(std::path::Path::to_path_buf),
                ..course_expert::CvOptions::default()
            },
            score: course_expert::ScoreOptions::default(),
            force: false,
        }
    }

    #[test]
    fn the_cache_key_tracks_the_sidecar_and_model_bytes() {
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("visual_cv.py");
        let model = dir.path().join("face.onnx");
        std::fs::write(&script, b"one").expect("script");
        std::fs::write(&model, b"m1").expect("model");
        let first = verify_cache_key(&args(&script, Some(&model)));
        std::fs::write(&script, b"two").expect("script");
        let second = verify_cache_key(&args(&script, Some(&model)));
        assert_ne!(first, second, "script content must invalidate the cache");
        std::fs::write(&model, b"m2").expect("model");
        let third = verify_cache_key(&args(&script, Some(&model)));
        assert_ne!(second, third, "model content must invalidate the cache");
        let without = verify_cache_key(&args(&script, None));
        assert_ne!(
            third, without,
            "selecting a model must invalidate the cache"
        );
        let default_model = dir
            .path()
            .join("models")
            .join("face_detection_yunet_2023mar.onnx");
        std::fs::create_dir_all(default_model.parent().expect("models")).expect("models dir");
        std::fs::write(&default_model, b"default-1").expect("default model");
        let bundled = verify_cache_key(&args(&script, None));
        assert_ne!(
            without, bundled,
            "an auto-discovered model must invalidate the cache"
        );
        std::fs::write(&default_model, b"default-2").expect("default model");
        assert_ne!(
            bundled,
            verify_cache_key(&args(&script, None)),
            "changing the auto-discovered model must invalidate the cache"
        );
    }

    #[test]
    fn the_cache_key_tracks_the_landmark_model() {
        let dir = tempfile::tempdir().expect("temp dir");
        let script = dir.path().join("visual_cv.py");
        let model = dir.path().join("face.onnx");
        let landmark = dir.path().join("face_landmarker_68.onnx");
        std::fs::write(&script, b"script").expect("script");
        std::fs::write(&model, b"model").expect("model");
        let before = verify_cache_key(&args(&script, Some(&model)));
        std::fs::write(&landmark, b"landmark-1").expect("landmark");
        let with = verify_cache_key(&args(&script, Some(&model)));
        assert_ne!(before, with, "an appearing landmark model must invalidate");
        std::fs::write(&landmark, b"landmark-2").expect("landmark");
        let changed = verify_cache_key(&args(&script, Some(&model)));
        assert_ne!(with, changed, "changing the landmark must invalidate");
    }

    #[test]
    fn a_missing_script_or_model_hashes_as_missing() {
        let dir = tempfile::tempdir().expect("temp dir");
        assert_eq!(file_hash(&dir.path().join("gone")), "missing");
    }
}
