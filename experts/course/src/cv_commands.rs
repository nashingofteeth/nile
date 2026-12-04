//! The visual CV command over `nile frames` PPM evidence.

use std::path::PathBuf;

use course_expert::CourseError;

use crate::{print_json, take, usage};

#[derive(Debug)]
pub(crate) struct VerifyCvArgs {
    frames_dir: PathBuf,
    python: PathBuf,
    script: PathBuf,
    sheet: Option<PathBuf>,
    cam: Option<i64>,
    timeout: std::time::Duration,
}

pub(crate) fn verify_cv_args(args: &[String]) -> Result<VerifyCvArgs, CourseError> {
    let defaults = course_expert::CvOptions::default();
    let mut frames_dir = None;
    let mut python = defaults.python;
    let mut script = defaults.script;
    let mut sheet = None;
    let mut cam = None;
    let mut timeout = 900_u64;
    let mut index = 0;
    while index < args.len() {
        if let Some(value) = take(args, &mut index, "--frames-dir")? {
            frames_dir = Some(PathBuf::from(value));
        } else if let Some(value) = take(args, &mut index, "--python")? {
            python = PathBuf::from(value);
        } else if let Some(value) = take(args, &mut index, "--script")? {
            script = PathBuf::from(value);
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
        } else {
            return Err(usage(format!("unexpected argument {:?}", args[index])));
        }
    }
    Ok(VerifyCvArgs {
        frames_dir: frames_dir.ok_or_else(|| usage("verify-cv needs --frames-dir DIR".into()))?,
        python,
        script,
        sheet,
        cam,
        timeout: std::time::Duration::from_secs(timeout),
    })
}

pub(crate) fn run_verify_cv(args: &VerifyCvArgs) -> Result<(), CourseError> {
    let frames = course_expert::run_cv(
        &args.frames_dir,
        args.sheet.as_deref(),
        &course_expert::CvOptions {
            python: args.python.clone(),
            script: args.script.clone(),
            cam: args.cam,
            timeout: args.timeout,
        },
    )?;
    if !frames.is_empty() && frames.iter().all(|frame| frame.cam.is_none()) {
        return Err(CourseError::Invalid(
            "frames have no camera; pass --cam for nile frames output".into(),
        ));
    }
    let score = course_expert::score_evidence(&frames, course_expert::ScoreOptions::default());
    print_json(&serde_json::json!({
        "frames": frames,
        "score": score,
    }))
}
