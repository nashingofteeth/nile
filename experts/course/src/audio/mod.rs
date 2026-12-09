//! Pure audio health, clipping events and sync correlation.

pub(crate) mod audio_scan;

use serde::{Deserialize, Serialize};

/// Mic health thresholds.
#[derive(Debug, Clone, Copy)]
pub struct AudioThresholds {
    /// Digital-silence mean.
    pub dead_db: f64,
    /// Low-level mean.
    pub low_db: f64,
    /// Clipping peak.
    pub clip_db: f64,
}

impl Default for AudioThresholds {
    fn default() -> Self {
        Self {
            dead_db: -80.0,
            low_db: -45.0,
            clip_db: -0.5,
        }
    }
}

/// Mic health verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioVerdict {
    /// `dead`, `check` or `ok`.
    pub verdict: String,
    /// Human flags.
    pub flags: Vec<String>,
}

/// Classify mean/peak levels and silence.
pub fn audio_verdict(
    mean_db: Option<f64>,
    max_db: Option<f64>,
    silent_seconds: f64,
    duration: Option<f64>,
    thresholds: AudioThresholds,
) -> AudioVerdict {
    if mean_db.is_some_and(|mean| mean.is_finite() && mean <= thresholds.dead_db) {
        return AudioVerdict {
            verdict: "dead".into(),
            flags: vec![format!(
                "digital silence (mean {} dB)",
                mean_db.unwrap_or_default()
            )],
        };
    }
    if duration.is_some_and(|duration| {
        duration.is_finite() && duration > 0.0 && silent_seconds >= duration * 0.9
    }) {
        let ratio = duration
            .map(|duration| (silent_seconds / duration * 100.0).round() as i64)
            .unwrap_or(0);
        return AudioVerdict {
            verdict: "dead".into(),
            flags: vec![format!("{ratio}% silence")],
        };
    }
    let mut flags = Vec::new();
    if mean_db.is_some_and(|mean| mean.is_finite() && mean < thresholds.low_db) {
        flags.push(format!(
            "low level (mean {} dB)",
            mean_db.unwrap_or_default()
        ));
    }
    if max_db.is_some_and(|peak| peak.is_finite() && peak >= thresholds.clip_db) {
        flags.push(format!(
            "clipping risk (peak {} dB)",
            max_db.unwrap_or_default()
        ));
    }
    AudioVerdict {
        verdict: if flags.is_empty() { "ok" } else { "check" }.into(),
        flags,
    }
}

/// One run of clipped seconds (end exclusive).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipEvent {
    /// First clipped second.
    pub start: f64,
    /// One past the last clipped second.
    pub end: f64,
    /// Clipped whole seconds.
    pub seconds: u32,
}

/// Group clipped seconds with a gap tolerance.
pub fn group_clip_events(seconds: &[f64], gap: f64) -> Vec<ClipEvent> {
    let mut xs: Vec<f64> = seconds
        .iter()
        .filter(|second| second.is_finite())
        .map(|second| second.floor())
        .collect();
    xs.sort_by(|a, b| a.total_cmp(b));
    xs.dedup_by(|a, b| (*a - *b).abs() < 1e-9);
    let mut out: Vec<ClipEvent> = Vec::new();
    for x in xs {
        if let Some(event) = out.last_mut()
            && x - (event.end - 1.0) <= gap
        {
            event.end = x + 1.0;
            event.seconds += 1;
        } else {
            out.push(ClipEvent {
                start: x,
                end: x + 1.0,
                seconds: 1,
            });
        }
    }
    out
}

/// A lesson take.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct AudioTake {
    /// Item id.
    #[serde(default)]
    pub item: Option<String>,
    /// Item title.
    #[serde(default)]
    pub title: Option<String>,
    /// Start seconds.
    pub start: f64,
    /// End seconds.
    pub end: f64,
}

/// A clip event matching a take.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InTakeEvent {
    /// Event start.
    pub start: f64,
    /// Event end.
    pub end: f64,
    /// Clip seconds.
    pub seconds: u32,
    /// Matching take.
    pub take: AudioTake,
}

/// Clip events that overlap a take.
pub fn clip_events_in_takes(
    events: &[ClipEvent],
    takes: &[AudioTake],
    pad: f64,
) -> Vec<InTakeEvent> {
    events
        .iter()
        .filter_map(|event| {
            let take = takes
                .iter()
                .find(|take| take.start <= event.end + pad && take.end >= event.start - pad)?;
            Some(InTakeEvent {
                start: event.start,
                end: event.end,
                seconds: event.seconds,
                take: take.clone(),
            })
        })
        .collect()
}

/// Clipping summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipVerdict {
    /// `ok` or `check`.
    pub verdict: String,
    /// Total clipped seconds.
    pub seconds: u32,
    /// Event count.
    pub events: usize,
    /// Events inside a take.
    pub in_takes: usize,
    /// Human note.
    pub note: String,
}

/// Summarize clip events.
pub fn clip_verdict(events: &[ClipEvent], in_takes: &[InTakeEvent]) -> ClipVerdict {
    let seconds: u32 = events.iter().map(|event| event.seconds).sum();
    if seconds == 0 {
        return ClipVerdict {
            verdict: "ok".into(),
            seconds: 0,
            events: 0,
            in_takes: 0,
            note: "no clipping".into(),
        };
    }
    let n = in_takes.len();
    ClipVerdict {
        verdict: if n == 0 { "ok" } else { "check" }.into(),
        seconds,
        events: events.len(),
        in_takes: n,
        note: if n == 0 {
            format!(
                "{seconds}s clipped in {} event(s), none inside a lesson take",
                events.len()
            )
        } else {
            format!(
                "{seconds}s clipped in {} event(s); {n} inside a lesson take — listen before using that take",
                events.len()
            )
        },
    }
}

/// The coverage-level audio block for one shoot.
///
/// Matches clipgen's `coverage.audio[key]`: the clip verdict plus the event
/// arrays. `events` is the array, not the verdict's count, so a report can
/// cite individual events.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CoverageAudio {
    /// `ok` or `check`.
    pub verdict: String,
    /// Total clipped seconds.
    pub seconds: u32,
    /// Events inside a take.
    pub in_takes: usize,
    /// Human note.
    pub note: String,
    /// Clipped runs.
    pub events: Vec<ClipEvent>,
    /// Events matching a lesson take.
    pub in_take_events: Vec<InTakeEvent>,
}

/// Build the coverage block from grouped events and take matches.
pub fn coverage_audio(events: &[ClipEvent], in_takes: &[InTakeEvent]) -> CoverageAudio {
    let verdict = clip_verdict(events, in_takes);
    CoverageAudio {
        verdict: verdict.verdict,
        seconds: verdict.seconds,
        in_takes: verdict.in_takes,
        note: verdict.note,
        events: events.to_vec(),
        in_take_events: in_takes.to_vec(),
    }
}

/// Smoothed absolute-value envelope.
pub fn audio_envelope(samples: &[f64], smooth: usize) -> Vec<f64> {
    let width = smooth.max(1);
    let mut out = Vec::with_capacity(samples.len());
    let mut acc = 0.0;
    for (index, sample) in samples.iter().enumerate() {
        acc += sample.abs();
        if index >= width {
            acc -= samples[index - width].abs();
        }
        out.push(acc / (index + 1).min(width) as f64);
    }
    out
}

/// Best lag between two envelopes by normalized cross-correlation.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioLag {
    /// Positive means `b` is later.
    pub lag: i64,
    /// Correlation in [-1, 1].
    pub corr: f64,
    /// Whether the correlation clears the threshold.
    pub confident: bool,
}

/// Correlate two envelopes.
pub fn best_audio_lag(a: &[f64], b: &[f64], max_lag: i64, min_corr: f64) -> AudioLag {
    let n = a.len().min(b.len());
    if n < 64 {
        return AudioLag {
            lag: 0,
            corr: 0.0,
            confident: false,
        };
    }
    let mut best = AudioLag {
        lag: 0,
        corr: f64::NEG_INFINITY,
        confident: false,
    };
    let n = n as i64;
    for lag in -max_lag..=max_lag {
        let start = 0.max(-lag);
        let end = (n).min(n - lag);
        let len = end - start;
        if len < 64 {
            continue;
        }
        let mut sx = 0.0;
        let mut sy = 0.0;
        let mut sxx = 0.0;
        let mut syy = 0.0;
        let mut sxy = 0.0;
        for index in start..end {
            let x = a[index as usize];
            let y = b[(index + lag) as usize];
            sx += x;
            sy += y;
            sxx += x * x;
            syy += y * y;
            sxy += x * y;
        }
        let len = len as f64;
        let cov = sxy - sx * sy / len;
        let vx = (sxx - sx * sx / len).max(0.0);
        let vy = (syy - sy * sy / len).max(0.0);
        let den = (vx * vy).sqrt();
        let corr = if den > 1e-12 { cov / den } else { 0.0 };
        if corr > best.corr {
            best = AudioLag {
                lag,
                corr,
                confident: false,
            };
        }
    }
    let confident = best.corr.is_finite() && best.corr >= min_corr;
    best.corr = if best.corr.is_finite() {
        (best.corr * 10_000.0).round() / 10_000.0
    } else {
        0.0
    };
    best.confident = confident;
    best
}

#[cfg(test)]
#[path = "audio_tests.rs"]
mod tests;
