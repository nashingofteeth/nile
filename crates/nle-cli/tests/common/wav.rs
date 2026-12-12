//! Read a PCM WAV's format and `data` chunk without decoding it.

use std::path::Path;

/// The parts of a WAV header the transcribe tests assert on.
pub struct Wav {
    pub duration: f64,
    sample_rate: u32,
    channels: u16,
    bits: u16,
    data: Vec<u8>,
}

impl Wav {
    /// Whether every sample in `[at, at + window)` is silence.
    pub fn silent_at(&self, at: f64, window: f64) -> bool {
        assert_eq!(self.bits, 16, "tests inspect 16-bit PCM");
        let frame_bytes = usize::from(self.channels) * 2;
        let start = (at * f64::from(self.sample_rate)).round() as usize * frame_bytes;
        let count = (window * f64::from(self.sample_rate)).round() as usize * frame_bytes;
        let end = start + count;
        assert!(end <= self.data.len(), "silent window past the WAV data");
        self.data[start..end]
            .chunks(2)
            .all(|sample| i16::from_le_bytes([sample[0], sample[1]]) == 0)
    }
}

/// Parse the chunks of a WAV written by ffmpeg.
pub fn read(path: &Path) -> Wav {
    let bytes = std::fs::read(path).expect("read the WAV");
    assert_eq!(&bytes[0..4], b"RIFF", "not a RIFF file");
    assert_eq!(&bytes[8..12], b"WAVE", "not a WAVE file");
    let mut fmt = None;
    let mut data = None;
    let mut at = 12;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32::from_le_bytes(bytes[at + 4..at + 8].try_into().unwrap()) as usize;
        let start = at + 8;
        let end = start + size;
        assert!(end <= bytes.len(), "truncated WAV chunk");
        match id {
            b"fmt " => {
                let channels = u16::from_le_bytes(bytes[start + 2..start + 4].try_into().unwrap());
                let sample_rate =
                    u32::from_le_bytes(bytes[start + 4..start + 8].try_into().unwrap());
                let bits = u16::from_le_bytes(bytes[start + 14..start + 16].try_into().unwrap());
                fmt = Some((sample_rate, channels, bits));
            }
            b"data" => data = Some(bytes[start..end].to_vec()),
            _ => {}
        }
        at = end + (size & 1);
    }
    let (sample_rate, channels, bits) = fmt.expect("missing fmt chunk");
    let data = data.expect("missing data chunk");
    let frame_bytes = f64::from(channels) * f64::from(bits / 8);
    let duration = data.len() as f64 / (f64::from(sample_rate) * frame_bytes);
    Wav {
        duration,
        sample_rate,
        channels,
        bits,
        data,
    }
}
