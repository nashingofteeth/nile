//! `clipgen cv`: parse the command's times/rates and resolve the child tools.

use std::path::PathBuf;
use std::time::Duration;

use nle_core::{Seconds, parse_rate, parse_time};

use crate::cli_args::CvCommand;

/// A sampling rate: `30000/1001`, an NTSC nickname, or plain seconds.
fn fps(value: &str) -> Result<Seconds, clip_expert::Error> {
    let trimmed = value.trim();
    let rate = parse_rate(trimmed)
        .or_else(|| match trimmed {
            "23.976" => Some(Seconds::new(24000, 1001)),
            "29.97" => Some(Seconds::new(30000, 1001)),
            "59.94" => Some(Seconds::new(60000, 1001)),
            _ => None,
        })
        .or_else(|| parse_time(trimmed).ok());
    match rate.filter(|rate| *rate > Seconds::from_integer(0)) {
        Some(rate) => Ok(rate),
        None => Err(clip_expert::Error::Invalid(format!(
            "invalid --fps {value:?} (try 30000/1001, 2, or 29.97)"
        ))),
    }
}

fn time(value: &str) -> Result<Seconds, clip_expert::Error> {
    parse_time(value).map_err(|error| clip_expert::Error::Invalid(error.to_string()))
}

/// Build the library request; `--project`/`--manifest` stay on `Session`.
pub(crate) fn request(command: &CvCommand) -> Result<clip_expert::CvRequest, clip_expert::Error> {
    if command.timeout == 0 {
        return Err(clip_expert::Error::Invalid(
            "--timeout must be at least 1 second".into(),
        ));
    }
    let python = command
        .python
        .clone()
        .or_else(|| std::env::var_os("CLIPGEN_PYTHON").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("python3"));
    let script = command
        .cv_script
        .clone()
        .or_else(|| std::env::var_os("CLIPGEN_CV_SCRIPT").map(PathBuf::from))
        .unwrap_or_else(clip_expert::default_cv_script);
    let nile = command
        .nile
        .clone()
        .or_else(|| std::env::var_os("NILE_BIN").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("nile"));
    Ok(clip_expert::CvRequest {
        asset: command.asset.clone(),
        start: time(&command.start)?,
        duration: command.duration.as_deref().map(time).transpose()?,
        fps: fps(&command.fps)?,
        out: command.out.clone(),
        sheet: command.sheet.clone(),
        cam: command.cam,
        width: command.width,
        height: command.height,
        face_model: command.face_model.clone(),
        landmark_model: command.landmark_model.clone(),
        python,
        script,
        nile,
        timeout: Duration::from_secs(command.timeout),
        frames_dir: command.frames_dir.clone(),
        keep_frames: command.keep_frames,
        allow_no_faces: command.allow_no_faces,
        crop_analysis: command.crop_analysis.clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rates_accept_plain_ntsc_and_rational_spellings() {
        assert_eq!(fps("2").expect("plain"), Seconds::from_integer(2));
        assert_eq!(
            fps("30000/1001").expect("rational"),
            Seconds::new(30000, 1001)
        );
        assert_eq!(
            fps("29.97").expect("NTSC nickname"),
            Seconds::new(30000, 1001)
        );
        assert!(fps("0").is_err(), "a zero rate is refused");
        assert!(fps("nope").is_err(), "garbage is refused");
    }
}
