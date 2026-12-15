//! `nile still`: one timeline composite frame as an image.

use std::fs;
use std::path::Path;

use anyhow::{Context, Result, bail};
use nle_core::{Project, Seconds, format_seconds, frames_to_seconds, parse_signed_time};
use serde::Serialize;

use crate::say;

/// `nile still …` arguments, already parsed by clap.
pub(crate) struct StillArgs<'a> {
    pub(crate) at: &'a str,
    pub(crate) out: &'a Path,
    pub(crate) sequence: Option<u32>,
    pub(crate) json: bool,
}

/// One timeline frame after quantizing `--at` onto the sequence's grid.
#[derive(Debug, Clone, PartialEq, Eq)]
struct StillFrame {
    sequence: u32,
    frame: i64,
    time: Seconds,
}

/// Resolve `--at` to the frame whose span contains it, using exact rational
/// arithmetic (never ffmpeg's float seek). Refuses an empty timeline and any
/// position outside `[0, dur)`.
fn resolve_frame(project: &Project, requested: Seconds) -> Result<StillFrame> {
    let zero = Seconds::from_integer(0);
    let end = project.timeline.end();
    if end <= zero {
        bail!("the timeline is empty — add clips first");
    }
    let Some(fps) = project.fps.filter(|fps| *fps > zero) else {
        bail!("no frame rate set — add a clip first");
    };
    if requested < zero {
        bail!(
            "--at {} is before the timeline start (0)",
            format_seconds(&requested)
        );
    }
    if requested >= end {
        bail!(
            "--at {} is at or past the timeline end ({})",
            format_seconds(&requested),
            format_seconds(&end)
        );
    }
    // floor(requested * fps), exact: requested >= 0 so the quotient floor is
    // integer division. i128 keeps the cross-product from overflowing i64.
    let num = i128::from(*requested.numer()) * i128::from(*fps.numer());
    let den = i128::from(*requested.denom()) * i128::from(*fps.denom());
    let frame = i64::try_from(num / den).context("--at is too large for a frame index")?;
    let time = frames_to_seconds(frame, fps)
        .context("the frame time is not representable at this frame rate")?;
    Ok(StillFrame {
        sequence: project.active_id(),
        frame,
        time,
    })
}

#[derive(Debug, Serialize)]
struct StillMetadata {
    sequence: u32,
    timeline_frame: u64,
    #[serde(with = "nle_core::time::rational_ser")]
    timeline_time: Seconds,
    output: String,
    width: u32,
    height: u32,
}

/// `nile still …`.
pub(crate) fn cmd_still(project_path: &Path, args: StillArgs<'_>) -> Result<()> {
    let mut project = Project::load(project_path)?;
    if let Some(id) = args.sequence {
        project.select_sequence(id)?;
    }
    let requested = parse_signed_time(args.at)
        .map_err(|e| anyhow::anyhow!("invalid time {:?} ({e})", args.at))?;
    let frame = resolve_frame(&project, requested)?;

    let out = args.out;
    if let Some(parent) = out.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    let file_name = out
        .file_name()
        .with_context(|| format!("{} names no image file", out.display()))?;
    let temp = super::image_temp_path(out, file_name);
    let render = || -> Result<nle_ffmpeg::graph::ExportPlan> {
        let plan = nle_ffmpeg::still_export_quiet(&project, frame.time, &temp)?;
        fs::rename(&temp, out)
            .with_context(|| format!("replacing {} with {}", out.display(), temp.display()))?;
        Ok(plan)
    };
    let plan = match render() {
        Ok(plan) => plan,
        Err(error) => {
            let _ = fs::remove_file(&temp);
            return Err(error);
        }
    };
    let metadata = StillMetadata {
        sequence: frame.sequence,
        timeline_frame: frame.frame as u64,
        timeline_time: frame.time,
        output: out.display().to_string(),
        width: plan.width,
        height: plan.height,
    };
    if args.json {
        say!("{}", serde_json::to_string_pretty(&metadata)?);
    } else {
        say!(
            "{} (sequence #{} · frame {} · {} s · {}x{})",
            metadata.output,
            metadata.sequence,
            metadata.timeline_frame,
            format_seconds(&frame.time),
            plan.width,
            plan.height
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::timeline::{Gap, Segment};

    fn project(fps: Seconds, seconds: i64) -> Project {
        let mut p = Project::new();
        p.fps = Some(fps);
        p.timeline.video_track_mut().unwrap().segments = vec![Segment::Gap(Gap {
            duration: Seconds::from_integer(seconds),
        })];
        p
    }

    #[test]
    fn a_position_between_frames_quantizes_to_the_containing_frame() {
        let p = project(Seconds::from_integer(30), 6);
        let frame = resolve_frame(&p, Seconds::new(7, 4)).expect("1.75 s");
        assert_eq!(frame.frame, 52, "floor(1.75 * 30)");
        assert_eq!(frame.time, Seconds::new(26, 15), "exact frame time");
        assert_eq!(frame.sequence, 1);
    }

    #[test]
    fn ntsc_quantization_uses_exact_rationals() {
        let p = project(Seconds::new(30000, 1001), 6);
        let frame = resolve_frame(&p, Seconds::new(6, 5)).expect("1.2 s");
        assert_eq!(frame.frame, 35);
        assert_eq!(frame.time, Seconds::new(7007, 6000));
    }

    #[test]
    fn out_of_range_and_empty_timelines_refuse() {
        let p = project(Seconds::from_integer(30), 6);
        let late = resolve_frame(&p, Seconds::from_integer(6))
            .unwrap_err()
            .to_string();
        assert!(late.contains("timeline end"), "{late}");
        let early = resolve_frame(&p, Seconds::from_integer(-1))
            .unwrap_err()
            .to_string();
        assert!(early.contains("before the timeline start"), "{early}");
        let empty = resolve_frame(&Project::new(), Seconds::from_integer(0))
            .unwrap_err()
            .to_string();
        assert!(empty.contains("timeline is empty"), "{empty}");
    }
}
