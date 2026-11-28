//! Sampling request specs: what to sample, on which clock, into what shape.
//!
//! The mode owns the window: a grid is `[start, start + duration)` at `fps`,
//! while an index request derives its decode window from the source's own
//! frames and `rate`. There is no field to leave stale on the other mode.

use std::collections::hash_map::DefaultHasher;
use std::hash::Hash;
use std::path::PathBuf;

use nle_core::Seconds;
use nle_core::frames_to_seconds;

use super::{MAX_INDEX_FRAMES, MAX_SAMPLE_BYTES, MAX_SAMPLE_FRAMES, SampleError};

/// How a frame request picks frames. A grid is a fresh sampling clock; index
/// requests name the source's own frames so a caller can ask "frame 137" and
/// get exactly that picture.
///
/// The mode owns the window: a grid is `[start, start + duration)` at `fps`,
/// an index request derives its decode window from the indices and the source
/// `rate`. That way there is no `fps` field to leave stale on an index
/// request.
#[derive(Debug, Clone, PartialEq, Eq)] #[rustfmt::skip]
pub enum FrameMode {
    /// Frame `i` is source time `start + i/fps`.
    Grid {
        /// Source time of frame 0.
        start: Seconds,
        /// Window length; frames are sampled up to `start + duration`.
        duration: Seconds,
        /// Sampling clock, in frames per second.
        fps: Seconds,
    },
    /// Frame `i` is source frame `indices[i]` at the source's `rate`, i.e.
    /// source time `indices[i] / rate`. Indices are strictly increasing, so
    /// payload order is request order: the sample preserves source-frame
    /// identity instead of resampling onto another clock.
    Indices { /** The source's own frame rate, in frames per second. */ rate: Seconds, /** Strictly increasing source frame numbers, 0-based. */ indices: Vec<u64> },
}

impl FrameMode {
    /// How many frames the request names (a grid floors
    /// `duration × fps`; it may pack fewer when the window runs past the
    /// media's end).
    pub fn frame_count(&self) -> u64 {
        match self {
            FrameMode::Grid { duration, fps, .. } => product_floor(*duration, *fps),
            FrameMode::Indices { indices, .. } => indices.len() as u64,
        }
    }

    /// The exact source time of frame `index`, or `None` past the request.
    pub fn time(&self, index: usize) -> Option<Seconds> {
        match self {
            FrameMode::Grid { start, fps, .. } => {
                if index as u64 >= self.frame_count() {
                    return None;
                }
                let index = i64::try_from(index).ok()?;
                let at = frames_to_seconds(index, *fps)?;
                Some(*start + at)
            }
            FrameMode::Indices { rate, indices } => {
                let source = i64::try_from(*indices.get(index)?).ok()?;
                frames_to_seconds(source, *rate)
            }
        }
    }

    /// The exact source times of the first `frames` packed frames.
    pub fn times(&self, frames: usize) -> Option<Vec<Seconds>> {
        (0..frames).map(|index| self.time(index)).collect()
    }

    /// The source frame indices, for an index request. A grid has no source
    /// frame identity: its times are not the media's own frame grid.
    pub fn indices(&self) -> Option<&[u64]> {
        match self {
            FrameMode::Grid { .. } => None,
            FrameMode::Indices { indices, .. } => Some(indices),
        }
    }

    /// Refuse a mode that cannot describe frames: a non-positive range/rate,
    /// no indices, indices out of order (which would reorder the payload), or
    /// an absurd count (the sampler would drop frames silently).
    pub fn validate(&self) -> Result<(), SampleError> {
        match self {
            FrameMode::Grid {
                start,
                duration,
                fps,
            } => {
                if *start < Seconds::from_integer(0) {
                    return Err(SampleError::InvalidSpec(
                        "start must not be negative".into(),
                    ));
                }
                if *duration <= Seconds::from_integer(0) {
                    return Err(SampleError::InvalidSpec("duration must be positive".into()));
                }
                if *fps <= Seconds::from_integer(0) {
                    return Err(SampleError::InvalidSpec("fps must be positive".into()));
                }
                if self.frame_count() == 0 {
                    return Err(SampleError::InvalidSpec(
                        "the range is shorter than one frame at this fps".into(),
                    ));
                }
            }
            FrameMode::Indices { rate, indices } => {
                if *rate <= Seconds::from_integer(0) {
                    return Err(SampleError::InvalidSpec("rate must be positive".into()));
                }
                if indices.is_empty() {
                    return Err(SampleError::InvalidSpec(
                        "an index request names no frames".into(),
                    ));
                }
                if !indices.windows(2).all(|pair| pair[0] < pair[1]) {
                    return Err(SampleError::InvalidSpec(
                        "frame indices must be strictly increasing".into(),
                    ));
                }
                if indices.last().is_some_and(|last| *last >= i64::MAX as u64) {
                    return Err(SampleError::InvalidSpec(
                        "frame index is too large to spell as a source time".into(),
                    ));
                }
                if indices.len() as u64 > MAX_INDEX_FRAMES {
                    return Err(SampleError::TooManyIndices {
                        frames: indices.len() as u64,
                        limit: MAX_INDEX_FRAMES,
                    });
                }
            }
        }
        let frames = self.frame_count();
        if frames > MAX_SAMPLE_FRAMES {
            return Err(SampleError::TooManyFrames {
                frames,
                limit: MAX_SAMPLE_FRAMES,
            });
        }
        Ok(())
    }

    pub(super) fn hash(&self, hasher: &mut DefaultHasher) {
        // Separate tags: a grid and an index list are different samples even
        // when they happen to name the same times.
        match self {
            FrameMode::Grid {
                start,
                duration,
                fps,
            } => {
                "frames-grid".hash(hasher);
                rational(hasher, *start);
                rational(hasher, *duration);
                rational(hasher, *fps);
            }
            FrameMode::Indices { rate, indices } => {
                "frames-indices".hash(hasher);
                rational(hasher, *rate);
                indices.hash(hasher);
            }
        }
    }
}

/// A frame-sampling request: the source, how to pick frames, and the RGB24
/// geometry.
///
/// A grid is `[start, start + duration)` at `fps` with `floor(duration × fps)`
/// frames; a range past the end of the media yields fewer frames, never
/// invented ones. An index request names exact source frames at `rate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSpec {
    /// Source file to sample.
    pub source: PathBuf,
    /// How frames are chosen; owns the request's clock and window.
    pub mode: FrameMode,
    /// Output width in pixels.
    pub width: u32,
    /// Output height in pixels.
    pub height: u32,
}

impl FrameSpec {
    /// How many frames the request asks for.
    pub fn frame_count(&self) -> u64 {
        self.mode.frame_count()
    }

    /// The exact source time of frame `index` (see [`FrameMode::time`]).
    pub fn time_of(&self, index: usize) -> Option<Seconds> {
        self.mode.time(index)
    }

    pub(super) fn validate(&self) -> Result<(), SampleError> {
        if self.width == 0 || self.height == 0 {
            return Err(SampleError::InvalidSpec(
                "width and height must be non-zero".into(),
            ));
        }
        self.mode.validate()?;
        let frames = self.frame_count();
        let stride = (self.width as u64)
            .checked_mul(self.height as u64)
            .and_then(|n| n.checked_mul(3))
            .ok_or_else(|| SampleError::InvalidSpec("frame size overflows".into()))?;
        let bytes = frames
            .checked_mul(stride)
            .ok_or_else(|| SampleError::InvalidSpec("the sample length overflows".into()))?;
        if bytes > MAX_SAMPLE_BYTES {
            return Err(SampleError::TooLarge {
                what: format!("{frames} frames at {}×{}", self.width, self.height),
                bytes,
                limit: MAX_SAMPLE_BYTES,
            });
        }
        Ok(())
    }
}

/// An audio-sampling request: the `[start, start + duration)` source range,
/// resampled to `sample_rate` and `channels`, packed as interleaved s16le.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSpec {
    /// Source file to sample.
    pub source: PathBuf,
    /// Inclusive start of the window, in source seconds.
    pub start: Seconds,
    /// Window length; samples are taken from `[start, start + duration)`.
    pub duration: Seconds,
    /// Output sample rate in Hz.
    pub sample_rate: u32,
    /// Output channel count; the payload is interleaved.
    pub channels: u16,
}

/// `floor(duration × sample_rate)` in exact integers, the one definition of an
/// audio sample count. The sampler, the CLI's `--window` conversion and the
/// sidecar request all cross-check counts against it, so they cannot disagree
/// by a rounding rule.
pub fn samples_in(duration: Seconds, sample_rate: u32) -> u64 {
    let numerator = i128::from(*duration.numer()) * i128::from(sample_rate);
    let denominator = i128::from(*duration.denom());
    if numerator <= 0 || denominator <= 0 {
        return 0;
    }
    (numerator / denominator).min(u64::MAX as i128) as u64
}

impl AudioSpec {
    /// Samples per channel in the requested range.
    pub fn sample_count(&self) -> u64 {
        samples_in(self.duration, self.sample_rate)
    }

    pub(super) fn validate(&self) -> Result<(), SampleError> {
        if self.start < Seconds::from_integer(0) {
            return Err(SampleError::InvalidSpec(
                "start must not be negative".into(),
            ));
        }
        if self.duration <= Seconds::from_integer(0) {
            return Err(SampleError::InvalidSpec("duration must be positive".into()));
        }
        if self.sample_rate == 0 {
            return Err(SampleError::InvalidSpec(
                "sample rate must be non-zero".into(),
            ));
        }
        if self.channels == 0 {
            return Err(SampleError::InvalidSpec(
                "channel count must be non-zero".into(),
            ));
        }
        if self.sample_count() == 0 {
            return Err(SampleError::InvalidSpec(
                "the range is shorter than one audio sample".into(),
            ));
        }
        let bytes = self
            .sample_count()
            .checked_mul(self.bytes_per_sample() as u64)
            .ok_or_else(|| SampleError::InvalidSpec("the sample length overflows".into()))?;
        if bytes > MAX_SAMPLE_BYTES {
            return Err(SampleError::TooLarge {
                what: format!(
                    "{} samples × {} channels",
                    self.sample_count(),
                    self.channels
                ),
                bytes,
                limit: MAX_SAMPLE_BYTES,
            });
        }
        Ok(())
    }

    pub(super) fn bytes_per_sample(&self) -> usize {
        self.channels as usize * 2
    }
}

/// `floor(a × b)` in exact integers. A `Ratio` multiply would already be
/// exact but can overflow `i64` for an absurd spec; `i128` holds the product
/// of two `i64` numerators, so a bad spec becomes a huge (clamped) count
/// rather than a panic in debug builds.
pub(super) fn product_floor(a: Seconds, b: Seconds) -> u64 {
    let numerator = *a.numer() as i128 * *b.numer() as i128;
    let denominator = *a.denom() as i128 * *b.denom() as i128;
    if numerator <= 0 || denominator <= 0 {
        return 0;
    }
    (numerator / denominator).min(u64::MAX as i128) as u64
}

pub(super) fn rational(hasher: &mut DefaultHasher, value: Seconds) {
    value.numer().hash(hasher);
    value.denom().hash(hasher);
}
