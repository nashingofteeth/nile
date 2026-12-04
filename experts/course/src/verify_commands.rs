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
    let cache_key = format!(
        "pad={}|fps={}|{}x{}|face={}|work={},{}|luma={}|motion={}",
        args.pad,
        args.fps,
        args.width,
        args.height,
        args.score.face_cam,
        args.score.work_cams[0],
        args.score.work_cams[1],
        args.score.min_luma,
        args.score.motion_min
    );
    let cache_key = format!(
        "{cache_key}|python={}|script={}",
        args.cv.python.display(),
        args.cv.script.display()
    );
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
