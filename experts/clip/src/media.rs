//! Rendered-media probes: duplicate frames, pumping and rendered-vs-source.
//!
//! The expert stays a protocol client: `nile frames --file` decodes the
//! rendered clip (and an optional source window) into small PPMs, and this
//! module measures them. Findings are appended to `clipgen audit`; nothing
//! here writes project state.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::error::Error;

/// The probe result appended to an audit report.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct MediaProbe {
    /// Human-facing findings.
    pub findings: Vec<String>,
    /// Number of duplicate-frame runs (two or more equal consecutive frames).
    pub duplicate_runs: usize,
    /// Longest duplicate run, in frames.
    pub longest_duplicate: usize,
    /// Luma standard deviation over the rendered clip.
    pub luma_std: f64,
    /// Brightness direction reversals above the probe's step.
    pub luma_reversals: usize,
    /// Mean absolute luma difference against the source, when supplied.
    pub source_diff: Option<f64>,
}

/// Sample `rendered` (and optionally `source`) and measure the probes.
///
/// `source_start` is the source file time that matches the rendered clip's
/// first frame; without a source the last probe is skipped.
pub fn probe_rendered(
    rendered: &Path,
    source: Option<&Path>,
    source_start: Option<f64>,
    project: &Path,
    nile: &Path,
    fps: f64,
    cuts: &[f64],
) -> Result<MediaProbe, Error> {
    if fps <= 0.0 || !fps.is_finite() {
        return Err(Error::Invalid("--probe-fps must be positive".into()));
    }
    let root = std::env::temp_dir().join(format!(
        "clipgen-media-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|value| value.as_nanos())
            .unwrap_or(0)
    ));
    let rendered_dir = root.join("rendered");
    let result = (|| {
        sample(nile, project, rendered, None, None, fps, &rendered_dir)?;
        let rendered_frames = read_ppms(&rendered_dir)?;
        if rendered_frames.is_empty() {
            return Err(Error::Invalid(
                "the rendered file produced no sampled frames".into(),
            ));
        }
        let luma: Vec<f64> = rendered_frames.iter().map(|frame| frame.luma).collect();
        let duplicate_runs = duplicate_runs(&rendered_frames);
        let longest_duplicate = duplicate_runs.iter().copied().max().unwrap_or(0);
        // A cut is a new shot: judge pumping inside one continuous shot, not
        // across an angle change (two cameras legitimately differ in luma).
        let (luma_std, luma_reversals) = worst_shot(&luma, cuts, fps);
        let mut findings = Vec::new();
        let runs = duplicate_runs.len();
        if runs > 0 {
            findings.push(format!(
                "duplicate frames: {runs} run(s), longest {longest_duplicate} sampled frame(s)"
            ));
        }
        if luma_std > 15.0 && luma_reversals >= 6 {
            findings.push(format!(
                "pumping: luma std {luma_std:.1} with {luma_reversals} reversals"
            ));
        }
        let mut source_diff = None;
        if let Some(source) = source {
            let duration = rendered_frames.len() as f64 / fps;
            let source_dir = root.join("source");
            sample(
                nile,
                project,
                source,
                Some(source_start.unwrap_or(0.0)),
                Some(duration),
                fps,
                &source_dir,
            )?;
            let source_frames = read_ppms(&source_dir)?;
            let diff = luma_diff(&luma, &source_frames);
            if let Some(diff) = diff {
                source_diff = Some(diff);
                if diff > 15.0 {
                    findings.push(format!(
                        "rendered/source luma differs by {diff:.1} (mean absolute)"
                    ));
                }
            }
        }
        Ok(MediaProbe {
            findings,
            duplicate_runs: runs,
            longest_duplicate,
            luma_std,
            luma_reversals,
            source_diff,
        })
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn sample(
    nile: &Path,
    project: &Path,
    file: &Path,
    start: Option<f64>,
    duration: Option<f64>,
    fps: f64,
    out: &Path,
) -> Result<(), Error> {
    let mut command = Command::new(nile);
    command
        .arg("-p")
        .arg(project)
        .arg("frames")
        .arg("--file")
        .arg(file)
        .arg("--fps")
        .arg(format!("{fps}"))
        .arg("--width")
        .arg("64")
        .arg("--height")
        .arg("36")
        .arg("--out")
        .arg(out);
    if let Some(start) = start {
        command.arg("--start").arg(format!("{start}"));
    }
    if let Some(duration) = duration {
        command.arg("--duration").arg(format!("{duration}"));
    }
    let output = command.output().map_err(|error| Error::ToolStart {
        program: nile.display().to_string(),
        detail: error.to_string(),
    })?;
    if !output.status.success() {
        return Err(Error::Invalid(format!(
            "nile frames failed for {}: {}",
            file.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    Ok(())
}

struct Frame {
    luma: f64,
    pixels: Vec<u8>,
}

fn read_ppms(dir: &Path) -> Result<Vec<Frame>, Error> {
    let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
        .map_err(|error| Error::Io {
            path: dir.to_path_buf(),
            detail: error.to_string(),
        })?
        .filter_map(|entry| entry.ok().map(|entry| entry.path()))
        .filter(|path| path.extension().is_some_and(|ext| ext == "ppm"))
        .collect();
    files.sort();
    files
        .iter()
        .map(|path| read_ppm(path))
        .collect::<Result<Vec<_>, _>>()
}

fn read_ppm(path: &Path) -> Result<Frame, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let mut fields = Vec::new();
    let mut index = 0;
    while fields.len() < 4 && index < bytes.len() {
        while index < bytes.len() && bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if bytes.get(index) == Some(&b'#') {
            while index < bytes.len() && bytes[index] != b'\n' {
                index += 1;
            }
            continue;
        }
        let start = index;
        while index < bytes.len() && !bytes[index].is_ascii_whitespace() {
            index += 1;
        }
        if start == index {
            break;
        }
        fields.push(String::from_utf8_lossy(&bytes[start..index]).into_owned());
    }
    if fields.first().map(String::as_str) != Some("P6") {
        return Err(Error::Invalid(format!("{}: not a P6 PPM", path.display())));
    }
    let width: usize = fields
        .get(1)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| Error::Invalid(format!("{}: bad PPM width", path.display())))?;
    let height: usize = fields
        .get(2)
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| Error::Invalid(format!("{}: bad PPM height", path.display())))?;
    index += 1;
    let pixels = bytes[index..].to_vec();
    if pixels.len() != width * height * 3 {
        return Err(Error::Invalid(format!(
            "{}: truncated PPM raster",
            path.display()
        )));
    }
    let luma = pixels
        .as_chunks::<3>()
        .0
        .iter()
        .map(|pixel| {
            0.2126 * f64::from(pixel[0])
                + 0.7152 * f64::from(pixel[1])
                + 0.0722 * f64::from(pixel[2])
        })
        .sum::<f64>()
        / (width * height).max(1) as f64;
    Ok(Frame { luma, pixels })
}

/// Run lengths of consecutive frames whose mean pixel difference is tiny.
fn duplicate_runs(frames: &[Frame]) -> Vec<usize> {
    let mut runs = Vec::new();
    let mut current = 1usize;
    for pair in frames.windows(2) {
        let diff = pair[0]
            .pixels
            .iter()
            .zip(&pair[1].pixels)
            .map(|(left, right)| (f64::from(*left) - f64::from(*right)).abs())
            .sum::<f64>()
            / pair[0].pixels.len().max(1) as f64;
        if diff < 1.5 {
            current += 1;
        } else {
            if current > 1 {
                runs.push(current);
            }
            current = 1;
        }
    }
    if current > 1 {
        runs.push(current);
    }
    runs
}

/// The noisiest continuous shot's luma spread and reversals.
fn worst_shot(values: &[f64], cuts: &[f64], fps: f64) -> (f64, usize) {
    let mut bounds = vec![0usize];
    for cut in cuts {
        if *cut <= 0.0 || !cut.is_finite() {
            continue;
        }
        let index = ((cut * fps).round() as usize).clamp(1, values.len().saturating_sub(1));
        bounds.push(index);
    }
    bounds.push(values.len());
    bounds.sort_unstable();
    bounds.dedup();
    let mut worst = (0.0, 0);
    for pair in bounds.windows(2) {
        let shot = &values[pair[0]..pair[1]];
        if shot.len() < 3 {
            continue;
        }
        let spread = std_dev(shot);
        let reversals = reversals(shot, 3.0);
        if spread > worst.0 {
            worst = (spread, reversals);
        }
    }
    worst
}

fn mean(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.iter().sum::<f64>() / values.len() as f64
}

fn std_dev(values: &[f64]) -> f64 {
    if values.len() < 2 {
        return 0.0;
    }
    let mean = mean(values);
    (values
        .iter()
        .map(|value| (value - mean).powi(2))
        .sum::<f64>()
        / values.len() as f64)
        .sqrt()
}

/// Direction changes larger than `step`, ignoring tiny noise.
fn reversals(values: &[f64], step: f64) -> usize {
    let mut last: f64 = 0.0;
    let mut count = 0;
    for pair in values.windows(2) {
        let delta = pair[1] - pair[0];
        if delta.abs() < step {
            continue;
        }
        if last != 0.0 && delta.signum() != last.signum() {
            count += 1;
        }
        last = delta;
    }
    count
}

fn luma_diff(rendered: &[f64], source: &[Frame]) -> Option<f64> {
    let count = rendered.len().min(source.len());
    if count == 0 {
        return None;
    }
    Some(
        rendered
            .iter()
            .zip(&source[..count])
            .map(|(left, right)| (left - right.luma).abs())
            .sum::<f64>()
            / count as f64,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(luma: f64, pixel: u8) -> Frame {
        Frame {
            luma,
            pixels: vec![pixel; 12],
        }
    }

    #[test]
    fn a_cut_does_not_count_as_pumping() {
        let values = [10.0, 10.0, 10.0, 40.0, 40.0, 40.0];
        assert!(worst_shot(&values, &[], 4.0).0 > 14.0);
        let (spread, _) = worst_shot(&values, &[0.75], 4.0);
        assert!(spread < 1.0, "each shot is steady, got {spread}");
    }

    #[test]
    fn duplicate_runs_and_pumping_are_measured() {
        let frames = vec![
            frame(10.0, 1),
            frame(10.0, 1),
            frame(10.0, 1),
            frame(40.0, 9),
            frame(10.0, 1),
            frame(40.0, 9),
        ];
        assert_eq!(duplicate_runs(&frames), vec![3]);
        assert!(reversals(&[10.0, 40.0, 10.0, 40.0], 3.0) >= 2);
        assert!(std_dev(&[10.0, 40.0]) > 10.0);
    }
}
