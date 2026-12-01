//! The bundled analyzers: frame/audio cross-checks and the pixel tasks.

use super::sidecar::{AudioRequest, FrameRequest};
use super::*;

/// The frame branch: cross-check the metadata against the request (shape,
/// counts, exact times/indices), then compute the task over the packed RGB24.
pub(super) fn frame_result(
    meta: &SampleMeta,
    data_path: &Path,
    requested: &FrameRequest,
    task: &Task,
) -> Result<ProductResult, SidecarError> {
    let SampleData::Frames {
        width,
        height,
        frames,
        times,
        indices,
    } = &meta.data
    else {
        return Err(SidecarError::CorruptInput(
            "the request samples frames but the metadata is audio".to_string(),
        ));
    };
    if *width != requested.width || *height != requested.height {
        return Err(SidecarError::CorruptInput(format!(
            "metadata is {width}×{height}, request is {}×{}",
            requested.width, requested.height
        )));
    }
    let wanted = requested.mode.frame_count();
    if *frames == 0 || *frames > wanted {
        return Err(SidecarError::CorruptInput(format!(
            "metadata has {frames} frames, request allows at most {wanted}"
        )));
    }
    // Times and source indices must be the ones the request names; a sample
    // from another clock is not the one this product would describe.
    let expected_times = requested
        .mode
        .times(*frames as usize)
        .ok_or_else(|| SidecarError::CorruptInput("frame times overflow".to_string()))?;
    if *times != expected_times {
        return Err(SidecarError::CorruptInput(
            "metadata frame times disagree with the request".to_string(),
        ));
    }
    match &requested.mode {
        FrameMode::Grid { .. } => {
            if indices.is_some() {
                return Err(SidecarError::CorruptInput(
                    "a grid sample records source frame indices".to_string(),
                ));
            }
        }
        FrameMode::Indices {
            indices: requested_indices,
            ..
        } => {
            if *frames as usize != requested_indices.len() {
                return Err(SidecarError::CorruptInput(format!(
                    "metadata packs {frames} of {} requested frames",
                    requested_indices.len()
                )));
            }
            if indices.as_deref() != Some(requested_indices.as_slice()) {
                return Err(SidecarError::CorruptInput(
                    "metadata source indices disagree with the request".to_string(),
                ));
            }
        }
    }
    let stride = (*width as u64)
        .checked_mul(*height as u64)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| SidecarError::CorruptInput("frame size overflows".to_string()))?;
    let expected = frames
        .checked_mul(stride)
        .ok_or_else(|| SidecarError::CorruptInput("payload length overflows".to_string()))?;
    if meta.bytes != expected {
        return Err(SidecarError::CorruptInput(format!(
            "metadata claims {} bytes, shape needs {expected}",
            meta.bytes
        )));
    }
    let data = std::fs::read(data_path)?;
    if data.len() as u64 != expected {
        return Err(SidecarError::CorruptInput(format!(
            "packed payload is {} bytes, expected {expected}",
            data.len()
        )));
    }

    match task {
        Task::MeanLuma => Ok(ProductResult::MeanLuma {
            luma_milli: mean_luma(&data, *width, *height, *frames)?,
        }),
        Task::SubjectBoxes {
            labels,
            floor_milli,
        } => {
            let FrameMode::Grid { start, fps, .. } = &requested.mode else {
                return Err(SidecarError::Unsupported(
                    "subject boxes need a grid sample; sample a window instead of exact indices"
                        .to_string(),
                ));
            };
            Ok(ProductResult::SubjectBoxes {
                grid: SampleGrid {
                    start: *start,
                    fps: *fps,
                    width: *width,
                    height: *height,
                },
                labels: labels.clone(),
                floor_milli: *floor_milli,
                frames: detect_subject_boxes(
                    &data,
                    *width,
                    *height,
                    *frames,
                    labels,
                    *floor_milli,
                )?,
            })
        }
        Task::AudioLevels { .. } => Err(SidecarError::Unsupported(
            "audio_levels needs an audio sample, not frames".to_string(),
        )),
        // The deterministic boundary double for an external task: echo the
        // packed shape and the request's opaque params. A real task is an
        // external executable; this only proves the wire/adoption contract.
        Task::External {
            name,
            params,
            window_samples,
        } => {
            if window_samples.is_some() {
                return Err(SidecarError::BadRequest(
                    "a frame task does not take an audio window".to_string(),
                ));
            }
            Ok(ProductResult::External {
                schema: name.clone(),
                data: serde_json::json!({
                    "frames": frames,
                    "width": width,
                    "height": height,
                    "params": params,
                }),
            })
        }
    }
}

/// The audio branch: cross-check rate/channels/count against the request and
/// metadata, then tile the packed interleaved s16le into RMS/peak windows.
pub(super) fn audio_result(
    meta: &SampleMeta,
    data_path: &Path,
    requested: &AudioRequest,
    task: &Task,
) -> Result<ProductResult, SidecarError> {
    let SampleData::Audio {
        sample_rate,
        channels,
        samples,
    } = &meta.data
    else {
        return Err(SidecarError::CorruptInput(
            "the request samples audio but the metadata is frames".to_string(),
        ));
    };
    if *sample_rate != requested.sample_rate || *channels != requested.channels {
        return Err(SidecarError::CorruptInput(format!(
            "metadata is {sample_rate} Hz × {channels} ch, request is {} Hz × {} ch",
            requested.sample_rate, requested.channels
        )));
    }
    if *samples == 0 || *samples > requested.sample_count() {
        return Err(SidecarError::CorruptInput(format!(
            "metadata has {samples} samples, request allows at most {}",
            requested.sample_count()
        )));
    }
    let unit = (*channels as u64)
        .checked_mul(2)
        .ok_or_else(|| SidecarError::CorruptInput("audio frame size overflows".to_string()))?;
    let expected = samples
        .checked_mul(unit)
        .ok_or_else(|| SidecarError::CorruptInput("payload length overflows".to_string()))?;
    if meta.bytes != expected {
        return Err(SidecarError::CorruptInput(format!(
            "metadata claims {} bytes, shape needs {expected}",
            meta.bytes
        )));
    }
    let data = std::fs::read(data_path)?;
    if data.len() as u64 != expected {
        return Err(SidecarError::CorruptInput(format!(
            "packed payload is {} bytes, expected {expected}",
            data.len()
        )));
    }
    let Task::AudioLevels { window_samples } = task else {
        if let Task::External {
            name,
            params,
            window_samples,
        } = task
        {
            return Ok(ProductResult::External {
                schema: name.clone(),
                data: serde_json::json!({
                    "samples": samples,
                    "sample_rate": sample_rate,
                    "channels": channels,
                    "window_samples": window_samples,
                    "params": params,
                }),
            });
        }
        return Err(SidecarError::Unsupported(format!(
            "task {} needs a frame sample, not audio",
            task.wire_name()
        )));
    };
    Ok(ProductResult::AudioLevels {
        start: requested.start,
        sample_rate: *sample_rate,
        channels: *channels,
        window_samples: *window_samples,
        windows: audio_windows(&data, *channels, *samples, *window_samples)?,
    })
}

/// Tile the packed PCM into `window_samples`-per-channel windows and compute
/// each window's RMS and peak. The last window may be short; earlier ones are
/// always full, which is the shape [`nle_core::analysis::ProductResult::AudioLevels`]
/// validates.
pub(super) fn audio_windows(
    pcm: &[u8],
    channels: u16,
    samples: u64,
    window_samples: u64,
) -> Result<Vec<AudioWindowLevel>, SidecarError> {
    let channels = usize::from(channels);
    let samples = usize::try_from(samples)
        .map_err(|_| SidecarError::CorruptInput("sample count exceeds memory".to_string()))?;
    let unit = channels
        .checked_mul(2)
        .ok_or_else(|| SidecarError::CorruptInput("audio frame size overflows".to_string()))?;
    let expected = samples
        .checked_mul(unit)
        .ok_or_else(|| SidecarError::CorruptInput("payload length overflows".to_string()))?;
    if pcm.len() != expected {
        return Err(SidecarError::CorruptInput(format!(
            "packed payload is {} bytes, expected {expected}",
            pcm.len()
        )));
    }
    if window_samples == 0 {
        return Err(SidecarError::BadRequest(
            "window_samples must be positive".to_string(),
        ));
    }
    let window_samples = usize::try_from(window_samples)
        .map_err(|_| SidecarError::BadRequest("window_samples exceeds memory".to_string()))?;
    let mut windows = Vec::new();
    let mut start = 0;
    while start < samples {
        let len = window_samples.min(samples - start);
        let frame = &pcm[start * unit..(start + len) * unit];
        let (rms_millionths, peak_millionths) = audio_level(frame);
        windows.push(AudioWindowLevel {
            start: start as u64,
            samples: len as u64,
            rms_millionths,
            peak_millionths,
        });
        start += len;
    }
    Ok(windows)
}

/// RMS and peak of one window of interleaved s16le, in millionths of full
/// scale. Integer arithmetic throughout: a float's last bit must never decide
/// an `a1-` address.
pub(super) fn audio_level(frame: &[u8]) -> (u32, u32) {
    let mut sum_sq: u128 = 0;
    let mut peak: u32 = 0;
    let mut count: u128 = 0;
    for sample in frame.as_chunks::<2>().0 {
        let value = i64::from(i16::from_le_bytes([sample[0], sample[1]]));
        let magnitude = value.unsigned_abs() as u32;
        peak = peak.max(magnitude);
        sum_sq += (value as i128 * value as i128) as u128;
        count += 1;
    }
    let peak_millionths = ((u128::from(peak) * 1_000_000 + 16_384) / 32_768) as u32;
    (rms_millionths(sum_sq, count), peak_millionths)
}

/// `round(1_000_000 × sqrt(sum_sq / count) / 32_768)`, exactly.
///
/// `floor(sqrt(a / b))` is `isqrt(floor(a / b))` for non-negative integers, and
/// one comparison with the midpoint picks the nearest integer. `u128` holds
/// the scaled sums even for a full 256 MiB sample.
fn rms_millionths(sum_sq: u128, count: u128) -> u32 {
    if count == 0 {
        return 0;
    }
    let scaled = sum_sq.saturating_mul(1_000_000 * 1_000_000);
    let full = count.saturating_mul(32_768 * 32_768);
    if full == 0 {
        return 0;
    }
    let floor = integer_sqrt(scaled / full);
    let midpoint = (2 * floor + 1) * (2 * floor + 1);
    let rounded = if scaled.saturating_mul(4) >= midpoint.saturating_mul(full) {
        floor + 1
    } else {
        floor
    };
    rounded.min(1_000_000) as u32
}

/// Newton's integer square root. `x >= 1` keeps `x + n / x` in range.
fn integer_sqrt(value: u128) -> u128 {
    if value < 2 {
        return value;
    }
    let mut x = value;
    let mut next = x.div_ceil(2);
    while next < x {
        x = next;
        next = (x + value / x) / 2;
    }
    x
}

pub(super) fn require_absolute(value: &str, what: &str) -> Result<PathBuf, SidecarError> {
    let path = Path::new(value);
    if !path.is_absolute() {
        return Err(SidecarError::BadRequest(format!(
            "{what} path is relative: {value:?}"
        )));
    }
    Ok(path.to_path_buf())
}

pub(super) fn is_hex16(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// Per-frame mean Rec. 709 luma, ×1000, computed in integer arithmetic.
///
/// The integer path is deliberate: the product's canonical bytes are hashed,
/// and a float's last-bit formatting must never decide an address. `u128`
/// holds the per-frame weighted sums even for a pathological 256 MiB sample.
pub(super) fn mean_luma(
    rgb: &[u8],
    width: u32,
    height: u32,
    frames: u64,
) -> Result<Vec<u32>, SidecarError> {
    let stride = (width as u64)
        .checked_mul(height as u64)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| SidecarError::CorruptInput("frame size overflows".to_string()))?;
    let stride = usize::try_from(stride)
        .map_err(|_| SidecarError::CorruptInput("frame size exceeds memory".to_string()))?;
    let count = usize::try_from(frames)
        .map_err(|_| SidecarError::CorruptInput("frame count exceeds memory".to_string()))?;
    let expected = count
        .checked_mul(stride)
        .ok_or_else(|| SidecarError::CorruptInput("payload length overflows".to_string()))?;
    if rgb.len() != expected {
        return Err(SidecarError::CorruptInput(format!(
            "packed payload is {} bytes, expected {expected}",
            rgb.len()
        )));
    }
    let pixels = width as u128 * height as u128;
    let mut result = Vec::with_capacity(count);
    for index in 0..count {
        let start = index * stride;
        let frame = &rgb[start..start + stride];
        let (mut red, mut green, mut blue) = (0_u128, 0_u128, 0_u128);
        for pixel in frame.as_chunks::<3>().0 {
            red += u128::from(pixel[0]);
            green += u128::from(pixel[1]);
            blue += u128::from(pixel[2]);
        }
        // Rec. 709 weights scaled by 10_000, so this is 10_000 × Σ luma.
        let scaled = 2126 * red + 7152 * green + 722 * blue;
        let numerator = scaled
            .checked_mul(1000)
            .ok_or_else(|| SidecarError::CorruptInput("luma sum overflows".to_string()))?;
        let denominator = 10_000 * pixels;
        let luma = (numerator + denominator / 2) / denominator;
        result.push(
            u32::try_from(luma)
                .map_err(|_| SidecarError::CorruptInput("luma exceeds 255000".to_string()))?,
        );
    }
    Ok(result)
}

/// The bundled deterministic subject task: a bounding box around the pixels
/// matching a colour label (`red`, `green`, `blue`, `white`, `black`). It is
/// the test double for the process boundary, not a face detector; an external
/// `--analyzer` is how real CV enters, with no ML in this binary.
pub(super) fn detect_subject_boxes(
    rgb: &[u8],
    width: u32,
    height: u32,
    frames: u64,
    labels: &[String],
    floor_milli: u32,
) -> Result<Vec<FrameBoxes>, SidecarError> {
    for label in labels {
        if Color::parse(label).is_none() {
            return Err(SidecarError::Unsupported(format!(
                "the bundled analyzer only detects the exact labels red/green/blue/white/black, not {label:?}; pass --analyzer for a real detector"
            )));
        }
    }
    let colors: Vec<(Color, &String)> = labels
        .iter()
        .map(|label| (Color::parse(label).expect("checked above"), label))
        .collect();
    if floor_milli > 1000 {
        return Err(SidecarError::BadRequest(format!(
            "floor_milli {floor_milli} is outside 0..=1000"
        )));
    }
    let stride = (width as u64)
        .checked_mul(height as u64)
        .and_then(|n| n.checked_mul(3))
        .ok_or_else(|| SidecarError::CorruptInput("frame size overflows".to_string()))?;
    let stride = usize::try_from(stride)
        .map_err(|_| SidecarError::CorruptInput("frame size exceeds memory".to_string()))?;
    let count = usize::try_from(frames)
        .map_err(|_| SidecarError::CorruptInput("frame count exceeds memory".to_string()))?;
    let expected = count
        .checked_mul(stride)
        .ok_or_else(|| SidecarError::CorruptInput("payload length overflows".to_string()))?;
    if rgb.len() != expected {
        return Err(SidecarError::CorruptInput(format!(
            "packed payload is {} bytes, expected {expected}",
            rgb.len()
        )));
    }
    let mut out = Vec::with_capacity(count);
    for index in 0..count {
        let frame = &rgb[index * stride..(index + 1) * stride];
        let mut boxes = Vec::new();
        for (color, label) in &colors {
            let Some(rect) = color_box(frame, width, height, *color) else {
                continue;
            };
            boxes.push(DetectedBox {
                subject: SubjectKey {
                    label: (*label).clone(),
                    id: None,
                },
                rect,
                confidence_milli: 1000,
            });
        }
        sort_detected_boxes(&mut boxes);
        boxes.retain(|detected| detected.confidence_milli >= floor_milli);
        out.push(FrameBoxes {
            index: index as u64,
            boxes,
        });
    }
    Ok(out)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Color {
    Red,
    Green,
    Blue,
    White,
    Black,
}

impl Color {
    /// The bundled detector's labels are exact lowercase class names; an
    /// external detector keeps whatever case its product declares.
    fn parse(label: &str) -> Option<Self> {
        match label {
            "red" => Some(Color::Red),
            "green" => Some(Color::Green),
            "blue" => Some(Color::Blue),
            "white" => Some(Color::White),
            "black" => Some(Color::Black),
            _ => None,
        }
    }

    fn matches(self, [red, green, blue]: [u8; 3]) -> bool {
        match self {
            Color::Red => red >= 128 && green <= 96 && blue <= 96,
            Color::Green => green >= 128 && red <= 96 && blue <= 96,
            Color::Blue => blue >= 128 && red <= 96 && green <= 96,
            Color::White => red >= 200 && green >= 200 && blue >= 200,
            Color::Black => red <= 60 && green <= 60 && blue <= 60,
        }
    }
}

fn color_box(frame: &[u8], width: u32, height: u32, color: Color) -> Option<BoxRect> {
    let mut bounds: Option<(u32, u32, u32, u32)> = None;
    for (pixel, rgb) in frame.as_chunks::<3>().0.iter().enumerate() {
        if !color.matches(*rgb) {
            continue;
        }
        let x = (pixel as u32) % width;
        let y = (pixel as u32) / width;
        bounds = Some(match bounds {
            Some((x0, y0, x1, y1)) => (x0.min(x), y0.min(y), x1.max(x), y1.max(y)),
            None => (x, y, x, y),
        });
    }
    let (x0, y0, x1, y1) = bounds?;
    let left = normalize_pixel(x0, width);
    let top = normalize_pixel(y0, height);
    let right = normalize_pixel(x1 + 1, width);
    let bottom = normalize_pixel(y1 + 1, height);
    Some(BoxRect {
        x: left,
        y: top,
        w: (right - left).max(1),
        h: (bottom - top).max(1),
    })
}

/// Pixel edge → millionths of the picture side, rounding to nearest.
fn normalize_pixel(value: u32, size: u32) -> u32 {
    ((u64::from(value) * 1_000_000 + u64::from(size) / 2) / u64::from(size)) as u32
}

// --------------------------------------------------------------- NDJSON
