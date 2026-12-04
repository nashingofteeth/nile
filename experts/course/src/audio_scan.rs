//! Scan a shoot's primary mic through nile's level analyzer.

use nle_core::Seconds;

use crate::error::CourseError;
use crate::model::{AudioHealth, CLIP_PEAK_MILLI, Inventory};
use crate::nile::{CourseNile, audio_windows};

/// The clipped seconds and aggregate health from one mic.
#[derive(Debug, Clone, PartialEq)]
pub struct ScannedAudio {
    /// Clipped whole seconds on the shoot clock.
    pub seconds: Vec<f64>,
    /// Aggregate health.
    pub health: AudioHealth,
}

/// Scan the first mic of one shoot at `window` resolution.
pub fn scan_mic(
    nile: &mut dyn CourseNile,
    inventory: &Inventory,
    shoot: &str,
    window: Seconds,
) -> Result<ScannedAudio, CourseError> {
    let shoot = inventory
        .shoots
        .iter()
        .find(|entry| entry.shoot == shoot)
        .ok_or_else(|| CourseError::Invalid(format!("shoot {shoot:?} is not in the inventory")))?;
    let mic = shoot
        .mics
        .first()
        .ok_or_else(|| CourseError::Invalid(format!("shoot {:?} has no mic", shoot.shoot)))?;
    let mut seconds = Vec::new();
    let mut windows = 0_u64;
    let mut peak = 0_u32;
    let mut rms = 0_u32;
    let mut clipped = 0_u64;
    for part in &mic.parts {
        if !part.asset_info.audio {
            continue;
        }
        let sample_rate = part.asset_info.sample_rate.unwrap_or(48_000);
        let channels = part.asset_info.channels.unwrap_or(1);
        let group_start = nle_core::secs_f64(&part.group_start);
        let file_start = nle_core::secs_f64(&part.file_start);
        for (offset, duration) in audio_windows(part.duration, sample_rate, channels) {
            let start = part.file_start + offset;
            let levels = nile.audio_levels(part.asset, start, duration, window)?;
            let Some(levels) = levels else {
                continue;
            };
            for level in levels {
                windows += 1;
                peak = peak.max(level.peak_millionths);
                rms = rms.max(level.rms_millionths);
                if level.peak_millionths >= CLIP_PEAK_MILLI {
                    clipped += 1;
                    seconds.push((group_start + level.start - file_start).floor());
                }
            }
        }
    }
    seconds.sort_by(|a, b| a.total_cmp(b));
    seconds.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    Ok(ScannedAudio {
        seconds,
        health: AudioHealth::classify(windows, peak, rms, clipped),
    })
}

#[cfg(test)]
#[path = "audio_scan_tests.rs"]
mod tests;
