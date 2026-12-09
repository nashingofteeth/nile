//! Liveness evidence from `nile frames` output (PPM stills plus a manifest).
//!
//! A dead camera is not a project fact: it is an observation about sampled
//! pixels. The expert reads the same evidence a human can inspect, computes
//! each frame's mean Rec. 709 luma, and calls a camera dead when every sampled
//! frame is near-black. No media is decoded here and no cache is touched.

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::error::CourseError;
use crate::model::{DEAD_LUMA_MILLI, Liveness};

/// The manifest `nile frames` writes beside its stills.
#[derive(Debug, Deserialize)]
struct FramesManifest {
    #[serde(default)]
    format: String,
    source: ManifestSource,
    frames: Vec<ManifestFrame>,
}

#[derive(Debug, Deserialize)]
struct ManifestSource {
    source: String,
    #[serde(default)]
    source_arg: String,
}

#[derive(Debug, Deserialize)]
struct ManifestFrame {
    file: String,
}

/// One sampled source: where it came from and each frame's mean luma.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The canonical source path recorded when it existed.
    pub source: String,
    /// The lexical path the sampler was given.
    pub source_arg: String,
    /// Mean luma per sampled frame, thousandths of full scale.
    pub luma_milli: Vec<u32>,
}

impl Evidence {
    /// Whether this evidence describes `asset`.
    pub fn matches(&self, asset: &Path) -> bool {
        same_path(&self.source, asset) || same_path(&self.source_arg, asset)
    }
}

fn same_path(recorded: &str, asset: &Path) -> bool {
    let recorded = Path::new(recorded);
    if recorded == asset {
        return true;
    }
    match (
        std::fs::canonicalize(recorded),
        std::fs::canonicalize(asset),
    ) {
        (Ok(left), Ok(right)) => left == right,
        _ => false,
    }
}

/// Load every `manifest.json` in `dirs` and the stills it names.
///
/// Each entry is one `nile frames --out` run (a directory or its
/// `manifest.json`); the command may be repeated.
pub fn load(dirs: &[PathBuf]) -> Result<Vec<Evidence>, CourseError> {
    let mut evidence = Vec::new();
    for dir in dirs {
        let manifest_path = if dir.file_name().is_some_and(|name| name == "manifest.json") {
            dir.clone()
        } else {
            dir.join("manifest.json")
        };
        let bytes =
            std::fs::read(&manifest_path).map_err(|e| CourseError::io(&manifest_path, e))?;
        let manifest: FramesManifest =
            serde_json::from_slice(&bytes).map_err(|e| CourseError::json(&manifest_path, e))?;
        if !manifest.format.is_empty() && manifest.format != "ppm" {
            return Err(CourseError::Invalid(format!(
                "{}: only PPM evidence is supported, found {:?}",
                manifest_path.display(),
                manifest.format
            )));
        }
        let base = manifest_path.parent().unwrap_or(Path::new("."));
        let mut luma_milli = Vec::with_capacity(manifest.frames.len());
        for frame in &manifest.frames {
            let still = base.join(&frame.file);
            let bytes = std::fs::read(&still).map_err(|e| CourseError::io(&still, e))?;
            luma_milli.push(ppm_mean_luma(&bytes).map_err(|detail| {
                CourseError::Invalid(format!("{}: {detail}", still.display()))
            })?);
        }
        evidence.push(Evidence {
            source: manifest.source.source,
            source_arg: manifest.source.source_arg,
            luma_milli,
        });
    }
    Ok(evidence)
}

/// Fold one source's samples into the liveness the inventory reports.
pub fn liveness(evidence: &Evidence) -> Option<Liveness> {
    let frames = u32::try_from(evidence.luma_milli.len()).ok()?;
    if frames == 0 {
        return None;
    }
    let sum: u64 = evidence.luma_milli.iter().map(|v| u64::from(*v)).sum();
    let mean = (sum / u64::from(frames)) as u32;
    let max = evidence.luma_milli.iter().copied().max().unwrap_or(0);
    let variance = evidence
        .luma_milli
        .iter()
        .map(|value| {
            let delta = i128::from(*value) - i128::from(mean);
            delta * delta
        })
        .sum::<i128>()
        / i128::from(frames);
    Some(Liveness {
        frames,
        mean_luma_milli: mean,
        max_luma_milli: max,
        variance_milli: u32::try_from(variance).unwrap_or(u32::MAX),
        dead: max <= DEAD_LUMA_MILLI,
    })
}

/// Parse one binary PPM (`P6`, 8-bit) and return its mean Rec. 709 luma in
/// thousandths (`255_000` = white).
pub fn ppm_mean_luma(bytes: &[u8]) -> Result<u32, String> {
    let mut cursor = 0usize;
    let magic = token(bytes, &mut cursor).ok_or("empty PPM")?;
    if magic != b"P6" {
        return Err(format!(
            "expected a binary PPM (P6), found {:?}",
            String::from_utf8_lossy(magic)
        ));
    }
    let width = number(token(bytes, &mut cursor).ok_or("missing PPM width")?)?;
    let height = number(token(bytes, &mut cursor).ok_or("missing PPM height")?)?;
    let maxval = number(token(bytes, &mut cursor).ok_or("missing PPM maxval")?)?;
    if maxval != 255 {
        return Err(format!(
            "only 8-bit PPM is supported, found maxval {maxval}"
        ));
    }
    if width == 0 || height == 0 {
        return Err("PPM has a zero dimension".into());
    }
    let pixels = usize::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(usize::try_from(height).ok()?))
        .and_then(|n| n.checked_mul(3))
        .ok_or("PPM dimensions overflow")?;
    // The single whitespace after maxval is the header/data separator.
    if bytes.get(cursor).is_some_and(|b| b.is_ascii_whitespace()) {
        cursor += 1;
    }
    let data = bytes
        .get(cursor..cursor + pixels)
        .ok_or("PPM payload is shorter than its dimensions")?;
    let mut sum: u64 = 0;
    for rgb in data.as_chunks::<3>().0 {
        sum += u64::from(2126 * u32::from(rgb[0]))
            + u64::from(7152 * u32::from(rgb[1]))
            + u64::from(722 * u32::from(rgb[2]));
    }
    let pixels = u64::from(width) * u64::from(height);
    // Coefficients are in 1/10000; divide by 10 for thousandths, then average.
    Ok((sum / 10 / pixels) as u32)
}

fn token<'a>(bytes: &'a [u8], cursor: &mut usize) -> Option<&'a [u8]> {
    loop {
        while bytes.get(*cursor).is_some_and(|b| b.is_ascii_whitespace()) {
            *cursor += 1;
        }
        if bytes.get(*cursor) == Some(&b'#') {
            while bytes.get(*cursor).is_some_and(|b| *b != b'\n') {
                *cursor += 1;
            }
            continue;
        }
        break;
    }
    let start = *cursor;
    while bytes.get(*cursor).is_some_and(|b| !b.is_ascii_whitespace()) {
        *cursor += 1;
    }
    (start < *cursor).then(|| &bytes[start..*cursor])
}

fn number(text: &[u8]) -> Result<u32, String> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| format!("invalid PPM number {:?}", String::from_utf8_lossy(text)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ppm(width: u32, height: u32, rgb: [u8; 3]) -> Vec<u8> {
        let mut out = format!("P6\n{width} {height}\n255\n").into_bytes();
        for _ in 0..width * height {
            out.extend_from_slice(&rgb);
        }
        out
    }

    #[test]
    fn mean_luma_uses_rec709_and_reads_comments() {
        assert_eq!(ppm_mean_luma(&ppm(2, 2, [255, 255, 255])).unwrap(), 255_000);
        assert_eq!(ppm_mean_luma(&ppm(2, 2, [0, 0, 0])).unwrap(), 0);
        assert_eq!(ppm_mean_luma(&ppm(1, 1, [255, 0, 0])).unwrap(), 54_213);
        let with_comment = b"P6\n# note\n1 1\n255\n\0\0\0".to_vec();
        assert_eq!(ppm_mean_luma(&with_comment).unwrap(), 0);
    }

    #[test]
    fn a_short_payload_is_refused() {
        let error = ppm_mean_luma(b"P6\n2 2\n255\n\xff\xff\xff").unwrap_err();
        assert!(error.contains("shorter"), "{error}");
    }

    #[test]
    fn liveness_marks_only_near_black_dead() {
        let dead = Evidence {
            source: "a".into(),
            source_arg: "a".into(),
            luma_milli: vec![0, 10, 0],
        };
        assert!(liveness(&dead).unwrap().dead);
        let live = Evidence {
            source: "a".into(),
            source_arg: "a".into(),
            luma_milli: vec![20_000, 30_000],
        };
        assert!(!liveness(&live).unwrap().dead);
    }
}
