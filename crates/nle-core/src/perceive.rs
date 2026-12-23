//! Bounded read-only perception slices: contact-sheet positions, transcript/
//! silence windows and loudness/silence windows.
//!
//! Nothing here spawns a process or reads a file: callers resolve the project,
//! stores or renderer; these functions own the exact rational arithmetic and
//! the hard bounds that keep evidence small and deterministic.

use serde::{Deserialize, Serialize};

use crate::analysis::{
    AnalysisProduct, AudioWindowLevel, ProductResult, Transcript, Word, is_product_hash,
};
use crate::project::{Project, Sequence};
use crate::time::{
    Seconds, checked_add, checked_div, checked_sub, format_seconds, frames_to_seconds, rational_ser,
};
use crate::timeline::{Segment, TrackKind};

/// Most cells in one contact sheet.
pub const MAX_SHEET_CELLS: usize = 12;
/// Most columns in one contact sheet.
pub const MAX_SHEET_COLUMNS: u32 = 6;
/// Cell width cap in pixels.
pub const MAX_SHEET_CELL_WIDTH: u32 = 320;
/// Cell height cap in pixels.
pub const MAX_SHEET_CELL_HEIGHT: u32 = 180;
/// Default cell width when the request omits it.
pub const DEFAULT_SHEET_CELL_WIDTH: u32 = 160;
/// Raw RGB sheet cap before encoding (12 × 320 × 180 × 3 = 2,073,600).
pub const MAX_SHEET_BYTES: u64 = 4 * 1024 * 1024;
/// Longest source/timeline slice in seconds for listen methods.
pub const MAX_SLICE_SECONDS: i64 = 3600;
/// Most transcript words one slice may return.
pub const MAX_TRANSCRIPT_WORDS: usize = 500;
/// Default transcript word cap.
pub const DEFAULT_TRANSCRIPT_WORDS: usize = 200;
/// Most silence gaps one transcript slice may return.
pub const MAX_SILENCE_GAPS: usize = 100;
/// Most level windows one listen slice may return.
pub const MAX_LEVEL_WINDOWS: usize = 500;
/// Default level window cap.
pub const DEFAULT_LEVEL_WINDOWS: usize = 100;

/// One cell position in a timeline contact sheet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SheetCell {
    /// Exact quantized timeline frame time.
    #[serde(with = "rational_ser")]
    pub time: Seconds,
    /// 0-based output frame index.
    pub frame: i64,
    /// Display label stamped into the cell (`0.5s`, `1.25s`, ...).
    pub label: String,
}

/// Resolve explicit times and/or picture cut points into bounded sheet cells.
pub fn sheet_cells(
    project: &Project,
    sequence: Option<u32>,
    times: &[Seconds],
    cuts: bool,
) -> Result<Vec<SheetCell>, String> {
    if times.len() > MAX_SHEET_CELLS {
        return Err(format!(
            "{} times exceeds the {MAX_SHEET_CELLS}-cell contact-sheet limit",
            times.len()
        ));
    }
    let sequence = match sequence {
        Some(id) => project
            .sequence(id)
            .ok_or_else(|| format!("sequence #{id} not found"))?,
        None => project.active_sequence(),
    };
    let fps = sequence
        .fps
        .filter(|fps| *fps > Seconds::from_integer(0))
        .ok_or_else(|| format!("sequence #{} has no frame rate", sequence.id))?;
    let end = sequence.timeline.end();
    if end <= Seconds::from_integer(0) {
        return Err(format!("sequence #{} timeline is empty", sequence.id));
    }
    let mut requested: Vec<Seconds> = times.to_vec();
    if cuts {
        let mut cut_points = cut_times(sequence);
        if cut_points.is_empty() {
            return Err(format!("sequence #{} has no picture cuts", sequence.id));
        }
        if cut_points.len() > MAX_SHEET_CELLS {
            return Err(format!(
                "sequence #{} has {} cut points; the limit is {MAX_SHEET_CELLS} — pass explicit times",
                sequence.id,
                cut_points.len()
            ));
        }
        requested.append(&mut cut_points);
    }
    if requested.is_empty() {
        return Err("pass at least one time or set cuts=true".into());
    }
    let mut cells = Vec::new();
    for requested in requested {
        let cell = quantize_cell(sequence, &fps, &end, &requested)?;
        if !cells
            .iter()
            .any(|existing: &SheetCell| existing.frame == cell.frame)
        {
            cells.push(cell);
        }
    }
    cells.sort_by_key(|a| a.frame);
    if cells.len() > MAX_SHEET_CELLS {
        return Err(format!(
            "the sheet has {} unique cells; the limit is {MAX_SHEET_CELLS}",
            cells.len()
        ));
    }
    Ok(cells)
}

fn cut_times(sequence: &Sequence) -> Vec<Seconds> {
    let mut cuts = Vec::new();
    for track in &sequence.timeline.tracks {
        if track.kind != TrackKind::Video {
            continue;
        }
        for (index, segment) in track.segments.iter().enumerate() {
            if !matches!(segment, Segment::Gap(_)) {
                cuts.push(track.start_of(index));
            }
        }
    }
    cuts.sort();
    cuts.dedup();
    cuts
}

fn quantize_cell(
    sequence: &Sequence,
    fps: &Seconds,
    end: &Seconds,
    requested: &Seconds,
) -> Result<SheetCell, String> {
    let zero = Seconds::from_integer(0);
    if *requested < zero || *requested >= *end {
        return Err(format!(
            "time {}s is outside sequence #{} [0, {}s)",
            format_seconds(requested),
            sequence.id,
            format_seconds(end)
        ));
    }
    let num = i128::from(*requested.numer()) * i128::from(*fps.numer());
    let den = i128::from(*requested.denom()) * i128::from(*fps.denom());
    if den <= 0 || num < 0 {
        return Err("time is not representable as a frame".into());
    }
    let frame = i64::try_from(num / den).map_err(|_| "frame index overflows".to_string())?;
    let time = frames_to_seconds(frame, *fps)
        .ok_or_else(|| format!("frame {frame} is not representable at the sequence rate"))?;
    Ok(SheetCell {
        time,
        frame,
        label: format!("{}s", format_seconds(&time)),
    })
}

/// One silence gap inside a transcript slice (exact source seconds).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SilenceGap {
    /// Gap start in source seconds.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Gap end in source seconds.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Exact gap duration (`end - start`).
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
}

/// A bounded transcript/silence slice for one asset window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TranscriptSlice {
    /// The asset the source times belong to.
    pub asset: u32,
    /// The transcript address (`t1-…`).
    pub transcript: String,
    /// Requested source window start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Requested source window end (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Bounded words overlapping the window, in source order.
    pub words: Vec<Word>,
    /// Silence gaps of at least `silence_min`, bounded.
    pub silences: Vec<SilenceGap>,
    /// Total overlapping words before the cap.
    pub total_words: usize,
    /// Whether words or silence gaps were truncated.
    pub truncated: bool,
}

/// Slice one transcript to a bounded source window with silence gaps.
#[allow(clippy::too_many_arguments)]
pub fn slice_transcript(
    transcript: &Transcript,
    hash: &str,
    start: Seconds,
    end: Seconds,
    silence_min: Seconds,
    max_words: usize,
) -> Result<TranscriptSlice, String> {
    validate_window(&start, &end)?;
    if silence_min <= Seconds::from_integer(0) {
        return Err("silence_min must be positive".into());
    }
    if max_words == 0 || max_words > MAX_TRANSCRIPT_WORDS {
        return Err(format!(
            "max_words must be between 1 and {MAX_TRANSCRIPT_WORDS}"
        ));
    }
    transcript
        .validate(None)
        .map_err(|error| error.to_string())?;
    let mut selected: Vec<&Word> = transcript
        .words
        .iter()
        .filter(|word| word.end > start && word.start < end)
        .collect();
    selected.sort_by(|a, b| (&a.start, &a.end, &a.text).cmp(&(&b.start, &b.end, &b.text)));
    let total_words = selected.len();
    let words: Vec<Word> = selected
        .iter()
        .take(max_words)
        .map(|word| (*word).clone())
        .collect();
    let (silences, gap_overflow) = silence_gaps(&selected, &start, &end, &silence_min);
    let truncated = total_words > max_words || gap_overflow;
    Ok(TranscriptSlice {
        asset: transcript.asset,
        transcript: hash.to_string(),
        start,
        end,
        words,
        silences,
        total_words,
        truncated,
    })
}

fn silence_gaps(
    words: &[&Word],
    start: &Seconds,
    end: &Seconds,
    silence_min: &Seconds,
) -> (Vec<SilenceGap>, bool) {
    let mut gaps = Vec::new();
    let mut overflow = false;
    let mut cursor = *start;
    for word in words {
        let word_start = word.start.min(*end);
        if word_start > cursor {
            let duration =
                checked_sub(&word_start, &cursor).unwrap_or_else(|| Seconds::from_integer(0));
            if duration >= *silence_min {
                if gaps.len() == MAX_SILENCE_GAPS {
                    overflow = true;
                } else {
                    gaps.push(SilenceGap {
                        start: cursor,
                        end: word_start,
                        duration,
                    });
                }
            }
        }
        if word.end > cursor {
            cursor = word.end.min(*end);
        }
        if cursor >= *end {
            break;
        }
    }
    if cursor < *end {
        let duration = checked_sub(end, &cursor).unwrap_or_else(|| Seconds::from_integer(0));
        if duration >= *silence_min {
            if gaps.len() == MAX_SILENCE_GAPS {
                overflow = true;
            } else {
                gaps.push(SilenceGap {
                    start: cursor,
                    end: *end,
                    duration,
                });
            }
        }
    }
    (gaps, overflow)
}

fn validate_window(start: &Seconds, end: &Seconds) -> Result<(), String> {
    let zero = Seconds::from_integer(0);
    if *start < zero {
        return Err("window start must not be negative".into());
    }
    if *end <= *start {
        return Err("window end must be after its start".into());
    }
    let length = checked_sub(end, start).ok_or_else(|| "window length overflows".to_string())?;
    if length > Seconds::from_integer(MAX_SLICE_SECONDS) {
        return Err(format!(
            "window is {}s; the limit is {MAX_SLICE_SECONDS}s",
            format_seconds(&length)
        ));
    }
    Ok(())
}

/// One loudness window in source seconds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LevelWindow {
    /// Source start of this window.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Source end of this window (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// RMS amplitude in millionths of full scale.
    pub rms_millionths: u32,
    /// Peak amplitude in millionths of full scale.
    pub peak_millionths: u32,
}

/// Aggregate over the returned level windows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct LevelSummary {
    /// Number of returned windows.
    pub windows: usize,
    /// Minimum RMS, if any window was returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_rms_millionths: Option<u32>,
    /// Maximum RMS, if any window was returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_rms_millionths: Option<u32>,
    /// Minimum peak, if any window was returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_peak_millionths: Option<u32>,
    /// Maximum peak, if any window was returned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_peak_millionths: Option<u32>,
    /// Windows whose peak is exactly zero.
    pub silent_windows: usize,
}

/// A bounded loudness/silence slice from one stored audio product.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioLevelSlice {
    /// Product address (`a1-…`).
    pub product: String,
    /// Requested source window start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Requested source window end (exclusive).
    #[serde(with = "rational_ser")]
    pub end: Seconds,
    /// Samples per second per channel.
    pub sample_rate: u32,
    /// Channel count.
    pub channels: u16,
    /// Window length in per-channel samples.
    pub window_samples: u64,
    /// Bounded windows overlapping the request, in source order.
    pub windows: Vec<LevelWindow>,
    /// Summary over the returned windows.
    pub summary: LevelSummary,
    /// Total overlapping windows before the cap.
    pub total_windows: usize,
    /// Whether windows were truncated.
    pub truncated: bool,
}

/// All `AudioLevels` windows overlapping a source window, with the effective
/// window endpoints (exact source seconds). Used by `slice_levels` and the
/// `audio_levels` catalog check; the product is already validated.
pub(crate) fn level_windows_in(
    product: &AnalysisProduct,
    start: Option<Seconds>,
    duration: Option<Seconds>,
) -> Result<(Seconds, Seconds, Vec<LevelWindow>), String> {
    let ProductResult::AudioLevels {
        start: product_start,
        sample_rate,
        windows,
        ..
    } = &product.result
    else {
        return Err(format!(
            "product is {}, not audio_levels",
            product_kind_name(product.result.kind())
        ));
    };
    let product_end = match windows.last() {
        Some(last) => offset_time(
            product_start,
            last.start.saturating_add(last.samples),
            *sample_rate,
        )?,
        None => *product_start,
    };
    let slice_start = start.unwrap_or(*product_start);
    let slice_end = match duration {
        Some(duration) => {
            if duration <= Seconds::from_integer(0) {
                return Err("duration must be positive".into());
            }
            checked_add(&slice_start, &duration)
                .ok_or_else(|| "window end overflows".to_string())?
        }
        None => product_end,
    };
    validate_window(&slice_start, &slice_end)?;
    if slice_start < *product_start || slice_end > product_end {
        return Err(format!(
            "window {}s–{}s is outside product {}s–{}s",
            format_seconds(&slice_start),
            format_seconds(&slice_end),
            format_seconds(product_start),
            format_seconds(&product_end)
        ));
    }
    let mut selected = Vec::new();
    for window in windows {
        let (window_start, window_end) = level_span(window, product_start, *sample_rate)?;
        if level_overlaps(&window_start, &window_end, &slice_start, &slice_end) {
            selected.push(LevelWindow {
                start: window_start,
                end: window_end,
                rms_millionths: window.rms_millionths,
                peak_millionths: window.peak_millionths,
            });
        }
    }
    Ok((slice_start, slice_end, selected))
}

/// Slice a stored `AudioLevels` product to a bounded source window.
pub fn slice_levels(
    hash: &str,
    product: &AnalysisProduct,
    start: Option<Seconds>,
    duration: Option<Seconds>,
    max_windows: usize,
) -> Result<AudioLevelSlice, String> {
    if !is_product_hash(hash) {
        return Err(format!("not a product hash: {hash:?}"));
    }
    if max_windows == 0 || max_windows > MAX_LEVEL_WINDOWS {
        return Err(format!(
            "max_windows must be between 1 and {MAX_LEVEL_WINDOWS}"
        ));
    }
    product
        .validate()
        .map_err(|error| format!("product is invalid: {error}"))?;
    let ProductResult::AudioLevels {
        sample_rate,
        channels,
        window_samples,
        ..
    } = &product.result
    else {
        return Err(format!(
            "product {hash} is {}, not audio_levels",
            product_kind_name(product.result.kind())
        ));
    };
    let (slice_start, slice_end, all) = level_windows_in(product, start, duration)?;
    let total_windows = all.len();
    let windows: Vec<LevelWindow> = all.into_iter().take(max_windows).collect();
    let summary = summarize_levels(&windows);
    let truncated = total_windows > windows.len();
    Ok(AudioLevelSlice {
        product: hash.to_string(),
        start: slice_start,
        end: slice_end,
        sample_rate: *sample_rate,
        channels: *channels,
        window_samples: *window_samples,
        windows,
        summary,
        total_windows,
        truncated,
    })
}

fn summarize_levels(windows: &[LevelWindow]) -> LevelSummary {
    let mut summary = LevelSummary {
        windows: windows.len(),
        ..LevelSummary::default()
    };
    for window in windows {
        summary.min_rms_millionths = Some(
            summary
                .min_rms_millionths
                .map_or(window.rms_millionths, |v| v.min(window.rms_millionths)),
        );
        summary.max_rms_millionths = Some(
            summary
                .max_rms_millionths
                .map_or(window.rms_millionths, |v| v.max(window.rms_millionths)),
        );
        summary.min_peak_millionths = Some(
            summary
                .min_peak_millionths
                .map_or(window.peak_millionths, |v| v.min(window.peak_millionths)),
        );
        summary.max_peak_millionths = Some(
            summary
                .max_peak_millionths
                .map_or(window.peak_millionths, |v| v.max(window.peak_millionths)),
        );
        if window.peak_millionths == 0 {
            summary.silent_windows += 1;
        }
    }
    summary
}

fn product_kind_name(kind: crate::analysis::ProductKind) -> &'static str {
    match kind {
        crate::analysis::ProductKind::MeanLuma => "mean_luma",
        crate::analysis::ProductKind::SubjectBoxes => "subject_boxes",
        crate::analysis::ProductKind::AudioLevels => "audio_levels",
        crate::analysis::ProductKind::External => "external",
    }
}

fn level_span(
    window: &AudioWindowLevel,
    product_start: &Seconds,
    sample_rate: u32,
) -> Result<(Seconds, Seconds), String> {
    let start = offset_time(product_start, window.start, sample_rate)?;
    let end = offset_time(
        product_start,
        window.start.saturating_add(window.samples),
        sample_rate,
    )?;
    Ok((start, end))
}

fn level_overlaps(a_start: &Seconds, a_end: &Seconds, b_start: &Seconds, b_end: &Seconds) -> bool {
    a_end > b_start && a_start < b_end
}

fn offset_time(base: &Seconds, samples: u64, rate: u32) -> Result<Seconds, String> {
    if rate == 0 {
        return Err("sample rate is zero".into());
    }
    let samples = i64::try_from(samples).map_err(|_| "sample count overflows".to_string())?;
    let delta = checked_div(
        &Seconds::from_integer(samples),
        &Seconds::from_integer(i64::from(rate)),
    )
    .ok_or_else(|| "sample time overflows".to_string())?;
    checked_add(base, &delta).ok_or_else(|| "sample time overflows".to_string())
}

#[cfg(test)]
mod tests;
