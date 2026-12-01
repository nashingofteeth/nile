//! Structural validation for the product payloads.

use crate::time::Seconds;

use super::ProductError;
use super::product::{
    AudioWindowLevel, BOX_MIN_SIDE, DetectedBox, FrameBoxes, MAX_EXTERNAL_PAYLOAD_BYTES,
    MAX_EXTERNAL_SCHEMA_LEN, SampleGrid,
};

pub(super) fn validate_subject_boxes(
    grid: &SampleGrid,
    labels: &[String],
    floor_milli: u32,
    frames: &[FrameBoxes],
) -> Result<(), ProductError> {
    if grid.start < Seconds::from_integer(0) {
        return Err(ProductError::Invalid(
            "the sample grid starts before zero".into(),
        ));
    }
    if grid.fps <= Seconds::from_integer(0) {
        return Err(ProductError::Invalid(
            "the sample grid needs a positive fps".into(),
        ));
    }
    if grid.width == 0 || grid.height == 0 {
        return Err(ProductError::Invalid(
            "the sample grid has a zero dimension".into(),
        ));
    }
    if labels.is_empty() {
        return Err(ProductError::Invalid("the product names no labels".into()));
    }
    if labels.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(ProductError::Invalid(
            "labels must be sorted and unique".into(),
        ));
    }
    if floor_milli > 1000 {
        return Err(ProductError::Invalid(format!(
            "the confidence floor {floor_milli} is outside 0..=1000"
        )));
    }
    if frames.is_empty() {
        return Err(ProductError::Invalid("the product has no frames".into()));
    }
    for (position, frame) in frames.iter().enumerate() {
        if frame.index != position as u64 {
            return Err(ProductError::Invalid(format!(
                "frame {position} records index {}",
                frame.index
            )));
        }
        if !boxes_in_order(&frame.boxes) {
            return Err(ProductError::Invalid(format!(
                "frame {position} boxes are not in canonical order"
            )));
        }
        for detected in &frame.boxes {
            if detected.subject.label.is_empty() {
                return Err(ProductError::Invalid(format!(
                    "frame {position} has an empty subject label"
                )));
            }
            if !labels.contains(&detected.subject.label) {
                return Err(ProductError::Invalid(format!(
                    "frame {position} uses label {:?}, not one it declared",
                    detected.subject.label
                )));
            }
            if detected.subject.id.as_deref() == Some("") {
                return Err(ProductError::Invalid(format!(
                    "frame {position} has an empty subject id"
                )));
            }
            let rect = detected.rect;
            if rect.w < BOX_MIN_SIDE || rect.h < BOX_MIN_SIDE {
                return Err(ProductError::Invalid(format!(
                    "frame {position} has a zero-side box"
                )));
            }
            if u64::from(rect.x) + u64::from(rect.w) > 1_000_000
                || u64::from(rect.y) + u64::from(rect.h) > 1_000_000
            {
                return Err(ProductError::Invalid(format!(
                    "frame {position} box leaves the sampled picture"
                )));
            }
            if detected.confidence_milli < floor_milli || detected.confidence_milli > 1000 {
                return Err(ProductError::Invalid(format!(
                    "frame {position} confidence {} is outside {floor_milli}..=1000",
                    detected.confidence_milli
                )));
            }
        }
    }
    Ok(())
}

pub(super) fn validate_audio_levels(
    start: Seconds,
    sample_rate: u32,
    channels: u16,
    window_samples: u64,
    windows: &[AudioWindowLevel],
) -> Result<(), ProductError> {
    if start < Seconds::from_integer(0) {
        return Err(ProductError::Invalid(
            "the audio window starts before zero".into(),
        ));
    }
    if sample_rate == 0 {
        return Err(ProductError::Invalid(
            "the audio window has a zero sample rate".into(),
        ));
    }
    if channels == 0 {
        return Err(ProductError::Invalid(
            "the audio window has zero channels".into(),
        ));
    }
    if window_samples == 0 {
        return Err(ProductError::Invalid(
            "the audio window length is zero samples".into(),
        ));
    }
    if windows.is_empty() {
        return Err(ProductError::Invalid(
            "the product has no audio windows".into(),
        ));
    }
    let mut expected = 0_u64;
    for (position, window) in windows.iter().enumerate() {
        if window.start != expected {
            return Err(ProductError::Invalid(format!(
                "audio window {position} starts at sample {} but the previous one ended at {expected}",
                window.start
            )));
        }
        if window.samples == 0 {
            return Err(ProductError::Invalid(format!(
                "audio window {position} is empty"
            )));
        }
        if window.samples > window_samples {
            return Err(ProductError::Invalid(format!(
                "audio window {position} has {} samples (window length {window_samples})",
                window.samples
            )));
        }
        // Every window but the last is full: a short middle window would leave
        // a hole the host's coverage check could not tell from a shorter sample.
        let last = position + 1 == windows.len();
        if !last && window.samples != window_samples {
            return Err(ProductError::Invalid(format!(
                "audio window {position} has {} of {window_samples} samples but is not last",
                window.samples
            )));
        }
        if window.rms_millionths > window.peak_millionths {
            return Err(ProductError::Invalid(format!(
                "audio window {position} has RMS {} above peak {}",
                window.rms_millionths, window.peak_millionths
            )));
        }
        if window.peak_millionths > 1_000_000 {
            return Err(ProductError::Invalid(format!(
                "audio window {position} peak {} is outside 0..=1000000",
                window.peak_millionths
            )));
        }
        expected = expected
            .checked_add(window.samples)
            .ok_or_else(|| ProductError::Invalid("the audio window coverage overflows".into()))?;
    }
    Ok(())
}

pub(super) fn validate_external(
    schema: &str,
    data: &serde_json::Value,
) -> Result<(), ProductError> {
    if schema.is_empty() {
        return Err(ProductError::Invalid(
            "the external product names no schema".into(),
        ));
    }
    if schema.len() > MAX_EXTERNAL_SCHEMA_LEN {
        return Err(ProductError::Invalid(format!(
            "the external schema is {} bytes (limit {MAX_EXTERNAL_SCHEMA_LEN})",
            schema.len()
        )));
    }
    // A plain token: printable ASCII with no spaces. A schema is an identity
    // (`clip.frame_stats/1`), not prose, and this keeps `analysis.list` output
    // and any keyed comparison free of whitespace surprises.
    if !schema.bytes().all(|byte| (0x21..=0x7e).contains(&byte)) {
        return Err(ProductError::Invalid(format!(
            "external schema {schema:?} must be a plain printable-ASCII token"
        )));
    }
    // The payload cap is measured on exactly the bytes the address hashes.
    let bytes = serde_json::to_vec(data).map_err(|error| {
        ProductError::Invalid(format!("the external payload is not JSON: {error}"))
    })?;
    if bytes.len() as u64 > MAX_EXTERNAL_PAYLOAD_BYTES {
        return Err(ProductError::Invalid(format!(
            "the external payload is {} bytes (limit {MAX_EXTERNAL_PAYLOAD_BYTES})",
            bytes.len()
        )));
    }
    Ok(())
}

fn boxes_in_order(boxes: &[DetectedBox]) -> bool {
    boxes.windows(2).all(|pair| {
        let (a, b) = (&pair[0], &pair[1]);
        (
            a.subject.label.as_str(),
            a.subject.id.as_deref(),
            std::cmp::Reverse(a.confidence_milli),
            a.rect.x,
            a.rect.y,
            a.rect.w,
            a.rect.h,
        ) <= (
            b.subject.label.as_str(),
            b.subject.id.as_deref(),
            std::cmp::Reverse(b.confidence_milli),
            b.rect.x,
            b.rect.y,
            b.rect.w,
            b.rect.h,
        )
    })
}

pub(super) fn is_hex16(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
