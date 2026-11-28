//! Packed sample payloads: RGB24 frames and interleaved s16le audio.
//!
//! These are the values the sampler returns and the cache stores. Their
//! accessors are total: an index past the payload is `None`, never a panic,
//! so a caller can address a frame without first trusting a metadata count.

use nle_core::Seconds;

/// The packed frames: `frames` × `height` rows of `width` RGB triples, plus
/// each frame's exact source time (and, for an index request, its source
/// frame number).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrameSample {
    width: u32,
    height: u32,
    rgb: Vec<u8>,
    times: Vec<Seconds>,
    indices: Option<Vec<u64>>,
}

impl FrameSample {
    pub(super) fn new(
        width: u32,
        height: u32,
        rgb: Vec<u8>,
        times: Vec<Seconds>,
        indices: Option<Vec<u64>>,
    ) -> Self {
        debug_assert_eq!(
            times.len(),
            rgb.len() / (width as usize * height as usize * 3)
        );
        Self {
            width,
            height,
            rgb,
            times,
            indices,
        }
    }

    /// Frame width in pixels.
    pub fn width(&self) -> u32 {
        self.width
    }

    /// Frame height in pixels.
    pub fn height(&self) -> u32 {
        self.height
    }

    /// Number of frames actually packed (≤ the spec's count when the range
    /// runs past the media's end).
    pub fn frame_count(&self) -> usize {
        self.rgb.len() / self.stride()
    }

    fn stride(&self) -> usize {
        self.width as usize * self.height as usize * 3
    }

    /// The whole packed buffer, row-major RGB24.
    pub fn rgb(&self) -> &[u8] {
        &self.rgb
    }

    /// Each frame's exact source time, in the same order as the frames.
    pub fn times(&self) -> &[Seconds] {
        &self.times
    }

    /// One frame's exact source time; `None` past the last frame.
    pub fn time(&self, index: usize) -> Option<&Seconds> {
        self.times.get(index)
    }

    /// The source frame numbers, for an index request (`None` for a grid).
    pub fn indices(&self) -> Option<&[u64]> {
        self.indices.as_deref()
    }

    /// One frame's RGB24 bytes; `None` past the last frame.
    pub fn frame(&self, index: usize) -> Option<&[u8]> {
        let stride = self.stride();
        let start = index.checked_mul(stride)?;
        let end = start.checked_add(stride)?;
        self.rgb.get(start..end)
    }

    /// One pixel's RGB triple; `None` outside the sample (including an index
    /// too large to address).
    pub fn pixel(&self, frame: usize, x: u32, y: u32) -> Option<[u8; 3]> {
        if x >= self.width || y >= self.height {
            return None;
        }
        let row = (y as usize)
            .checked_mul(self.width as usize)?
            .checked_add(x as usize)?
            .checked_mul(3)?;
        let offset = frame.checked_mul(self.stride())?.checked_add(row)?;
        let end = offset.checked_add(3)?;
        let px = self.rgb.get(offset..end)?;
        Some([px[0], px[1], px[2]])
    }
}

/// Interleaved s16le PCM for one audio range.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioSample {
    sample_rate: u32,
    channels: u16,
    pcm: Vec<u8>,
}

impl AudioSample {
    pub(super) fn new(sample_rate: u32, channels: u16, pcm: Vec<u8>) -> Self {
        Self {
            sample_rate,
            channels,
            pcm,
        }
    }

    /// The sample rate of the packed PCM, in Hz.
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// The number of interleaved channels.
    pub fn channels(&self) -> u16 {
        self.channels
    }

    /// Samples per channel actually packed.
    pub fn samples(&self) -> usize {
        self.pcm.len() / (self.channels as usize * 2)
    }

    /// Interleaved little-endian i16 samples.
    pub fn pcm(&self) -> &[u8] {
        &self.pcm
    }
}
