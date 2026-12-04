//! The visual CV command over `nile frames` PPM evidence.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{print_json, take, usage};

#[derive(Debug)]
pub(crate) struct VerifyCvArgs {
    frames_dir: PathBuf,
    python: PathBuf,
    script: PathBuf,
    face_model: Option<PathBuf>,
    sheet: Option<PathBuf>,
    cam: Option<i64>,
    timeout: std::time::Duration,
    face_cam: f64,
    work_cams: [f64; 2],
    min_luma: f64,
    motion_min: f64,
}

pub(crate) fn verify_cv_args(args: &[String]) -> Result<VerifyCvArgs, CourseError> {
    let defaults = course_expert::CvOptions::default();
    let mut frames_dir = None;
    let mut python = defaults.python;
    let mut script = defaults.script;
    let mut face_model = defaults.face_model;
    let mut sheet = None;
    let mut cam = None;
    let mut timeout = 900_u64;
    let defaults_score = course_expert::ScoreOptions::default();
    let mut face_cam = defaults_score.face_cam;
    let mut work_cams = defaults_score.work_cams;
    let mut min_luma = defaults_score.min_luma;
    let mut motion_min = defaults_score.motion_min;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--frames-dir")? {
            frames_dir = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--python")? {
            python = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--script")? {
            script = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--face-model")? {
            face_model = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--sheet")? {
            sheet = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--cam")? {
            cam = Some(
                value
                    .parse()
                    .map_err(|_| usage(format!("--cam expects a number, got {value:?}")))?,
            );
        } else if let Some(value) = take(args, &mut index, "--timeout")? {
            timeout = value
                .parse()
                .map_err(|_| usage(format!("--timeout expects seconds, got {value:?}")))?;
        } else if let Some(value) = take(args, &mut index, "--face-cam")? {
            face_cam = finite(&value, "--face-cam")?;
        } else if let Some(value) = take(args, &mut index, "--work-cams")? {
            let cams: Vec<f64> = value
                .split(',')
                .map(|cam| finite(cam, "--work-cams"))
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
    Ok(VerifyCvArgs {
        frames_dir: frames_dir.ok_or_else(|| usage("verify-cv needs --frames-dir DIR".into()))?,
        python,
        script,
        face_model,
        sheet,
        cam,
        timeout: std::time::Duration::from_secs(timeout),
        face_cam,
        work_cams,
        min_luma,
        motion_min,
    })
}

fn finite(value: &str, flag: &str) -> Result<f64, CourseError> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| usage(format!("{flag} expects a finite number, got {value:?}")))
}

pub(crate) fn run_verify_cv(args: &VerifyCvArgs) -> Result<(), CourseError> {
    let frames = course_expert::run_cv(
        &args.frames_dir,
        args.sheet.as_deref(),
        &course_expert::CvOptions {
            python: args.python.clone(),
            script: args.script.clone(),
            cam: args.cam,
            face_model: args.face_model.clone(),
            timeout: args.timeout,
        },
    )?;
    if !frames.is_empty() && frames.iter().all(|frame| frame.cam.is_none()) {
        return Err(CourseError::Invalid(
            "frames have no camera; pass --cam for nile frames output".into(),
        ));
    }
    let score = course_expert::score_evidence(
        &frames,
        course_expert::ScoreOptions {
            face_cam: args.face_cam,
            work_cams: args.work_cams,
            min_luma: args.min_luma,
            motion_min: args.motion_min,
        },
    );
    print_json(&serde_json::json!({
        "frames": frames,
        "score": score,
    }))
}
