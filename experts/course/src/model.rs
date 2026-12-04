//! The inventory and planner model: shoots, groups, liveness, audio and gaps.
//!
//! Times are exact [`Seconds`] and serialize as `"numerator/denominator"`
//! strings, so an artifact is byte-stable and readable by hand.

use std::collections::BTreeMap;

use nle_core::Seconds;
use nle_core::time::rational_ser;
use serde::{Deserialize, Serialize};

/// A camera is dead when every sampled frame's mean luma is at or below this
/// millionths-of-full-scale value (3.1%).
pub const DEAD_LUMA_MILLI: u32 = 8_000;

/// A mic is clipped when any window's peak reaches this millionths value.
pub const CLIP_PEAK_MILLI: u32 = 990_000;

/// A transcript hole at least this long is a pickup.
pub fn transcript_gap() -> Seconds {
    Seconds::new(3, 1)
}

/// A half-open interval on one clock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Span {
    /// Inclusive start.
    #[serde(with = "rational_ser")]
    pub start: Seconds,
    /// Exclusive end.
    #[serde(with = "rational_ser")]
    pub end: Seconds,
}

impl Span {
    /// A new span; the caller owns the ordering invariant.
    pub fn new(start: Seconds, end: Seconds) -> Self {
        Self { start, end }
    }

    /// Whether this span contains `at`.
    pub fn contains(&self, at: &Seconds) -> bool {
        self.start <= *at && *at < self.end
    }

    /// Length in exact seconds.
    pub fn len(&self) -> Seconds {
        self.end - self.start
    }
}

/// A group's role, parsed from `<shoot>/CAM 3` and `<shoot>/MIC 1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum Role {
    /// A camera source.
    Camera {
        /// Camera number.
        number: u32,
    },
    /// A microphone source.
    Mic {
        /// Mic number.
        number: u32,
    },
}

/// The shoot and role a media group names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct GroupKey {
    /// Shoot id (`S1`, `S2`, ...).
    pub shoot: String,
    /// Camera or mic role.
    pub role: Role,
}

impl GroupKey {
    /// Parse `S1/CAM 3`, `S2/MIC 1`, or a bare `CAM 3` (read as `S1`).
    pub fn parse(name: &str) -> Option<Self> {
        let name = name.trim();
        let (shoot, rest) = match name.split_once('/') {
            Some((shoot, rest)) => (shoot.trim(), rest.trim()),
            None => ("S1", name),
        };
        if shoot.is_empty() {
            return None;
        }
        let upper = rest.to_ascii_uppercase();
        let (role, end) = if let Some(pos) = upper.find("CAM") {
            let mut rest = &upper[pos + 3..];
            rest = rest.strip_prefix("ERA").unwrap_or(rest);
            (true, rest)
        } else {
            let pos = upper.find("MIC")?;
            (false, &upper[pos + 3..])
        };
        let digits: String = end
            .trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect();
        let number: u32 = digits.parse().ok()?;
        if number == 0 {
            return None;
        }
        Some(Self {
            shoot: shoot.to_string(),
            role: if role {
                Role::Camera { number }
            } else {
                Role::Mic { number }
            },
        })
    }

    /// The group spelling this key expects.
    pub fn name(&self) -> String {
        match self.role {
            Role::Camera { number } => format!("{}/CAM {number}", self.shoot),
            Role::Mic { number } => format!("{}/MIC {number}", self.shoot),
        }
    }
}

/// One probed media file in the pool.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AssetInventory {
    /// Pool id.
    pub id: u32,
    /// Stored path.
    pub path: String,
    /// Probed duration.
    #[serde(default, with = "rational_ser::option")]
    pub duration: Option<Seconds>,
    /// Picture width.
    pub width: Option<u32>,
    /// Picture height.
    pub height: Option<u32>,
    /// Probed frame rate.
    #[serde(default, with = "rational_ser::option")]
    pub fps: Option<Seconds>,
    /// Whether an audio stream exists.
    pub audio: bool,
    /// Probed audio sample rate, when the file has audio.
    pub sample_rate: Option<u32>,
    /// Probed audio channel count, when the file has audio.
    pub channels: Option<u16>,
}

impl AssetInventory {
    /// Whether the probe found a usable picture stream.
    pub fn has_video(&self) -> bool {
        self.width.is_some_and(|width| width > 0) && self.height.is_some_and(|height| height > 0)
    }
}

/// One part of a logical group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PartInventory {
    /// Pool asset id.
    pub asset: u32,
    /// Asset path.
    pub path: String,
    /// Start on the group clock.
    #[serde(with = "rational_ser")]
    pub group_start: Seconds,
    /// Start inside the asset file.
    #[serde(default, with = "rational_ser")]
    pub file_start: Seconds,
    /// Part length.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Probe facts.
    pub asset_info: AssetInventory,
    /// Frame liveness, when evidence exists.
    pub liveness: Option<Liveness>,
}

/// Liveness measured from sampled frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Liveness {
    /// Frames sampled.
    pub frames: u32,
    /// Mean luma across frames, thousandths of full scale.
    pub mean_luma_milli: u32,
    /// Brightest sampled frame's mean luma.
    pub max_luma_milli: u32,
    /// Variance across frame means.
    pub variance_milli: u32,
    /// Whether every sampled frame is near-black.
    pub dead: bool,
}

/// A camera group's liveness across its parts.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LivenessSummary {
    /// No frame evidence.
    Unknown,
    /// Every measured part is live.
    Live,
    /// Every measured part is dead.
    Dead,
    /// Some parts are dead and some live.
    Mixed,
}

/// A mic's audio-level status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AudioStatus {
    /// No audio product or no windows.
    Unknown,
    /// Every window is silent.
    Silent,
    /// Peak below the hot threshold.
    Healthy,
    /// Peak at or above 90% of full scale.
    Hot,
    /// Peak at or above the clipping threshold.
    Clipped,
}

/// Aggregated audio levels for one asset.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct AudioHealth {
    /// Windows measured.
    pub windows: u64,
    /// Loudest window peak, millionths of full scale.
    pub peak_milli: u32,
    /// Loudest window RMS, millionths of full scale.
    pub rms_milli: u32,
    /// Windows whose peak reached [`CLIP_PEAK_MILLI`].
    pub clipped_windows: u64,
    /// Classified status.
    pub status: AudioStatus,
}

impl AudioHealth {
    /// Classify aggregate peaks into the one status the report shows.
    pub fn classify(windows: u64, peak_milli: u32, rms_milli: u32, clipped_windows: u64) -> Self {
        let status = if windows == 0 {
            AudioStatus::Unknown
        } else if peak_milli == 0 {
            AudioStatus::Silent
        } else if clipped_windows > 0 || peak_milli >= CLIP_PEAK_MILLI {
            AudioStatus::Clipped
        } else if peak_milli >= 900_000 {
            AudioStatus::Hot
        } else {
            AudioStatus::Healthy
        };
        Self {
            windows,
            peak_milli,
            rms_milli,
            clipped_windows,
            status,
        }
    }
}

/// One transcript's coverage of one asset.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptCoverage {
    /// Asset the words belong to.
    pub asset: u32,
    /// Content address (`t1-…`).
    pub hash: String,
    /// Words in the transcript.
    pub words: u64,
    /// Summed word durations.
    #[serde(with = "rational_ser")]
    pub covered: Seconds,
    /// Holes of at least [`transcript_gap()`], including leading/trailing ones.
    pub gaps: Vec<Span>,
}

impl TranscriptCoverage {
    /// A transcript with no words.
    pub fn empty(asset: u32) -> Self {
        Self {
            asset,
            hash: String::new(),
            words: 0,
            covered: Seconds::from_integer(0),
            gaps: Vec::new(),
        }
    }
}

/// One camera group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CameraInventory {
    /// Group name.
    pub group: String,
    /// Camera number.
    pub number: u32,
    /// Ordered parts.
    pub parts: Vec<PartInventory>,
    /// Group duration.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Liveness across the parts.
    pub liveness: LivenessSummary,
}

/// One mic group.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MicInventory {
    /// Group name.
    pub group: String,
    /// Mic number.
    pub number: u32,
    /// Ordered parts.
    pub parts: Vec<PartInventory>,
    /// Group duration.
    #[serde(with = "rational_ser")]
    pub duration: Seconds,
    /// Aggregated audio health across the parts.
    pub health: AudioHealth,
    /// Transcript coverage per part asset.
    pub transcripts: Vec<TranscriptCoverage>,
}

/// How a shoot's camera and mic clocks line up.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SyncNote {
    /// Whether the longest camera and mic groups end together.
    pub aligned: bool,
    /// Human-readable note.
    pub note: String,
}

/// One shoot: cameras and mics sharing a shoot id.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ShootInventory {
    /// Shoot id.
    pub shoot: String,
    /// Camera groups, ordered by camera number.
    pub cameras: Vec<CameraInventory>,
    /// Mic groups, ordered by mic number.
    pub mics: Vec<MicInventory>,
    /// Sync observation.
    pub sync: SyncNote,
}

impl ShootInventory {
    /// The longest camera group's end, or zero.
    pub fn camera_end(&self) -> Seconds {
        self.cameras
            .iter()
            .map(|cam| cam.duration)
            .max()
            .unwrap_or(Seconds::from_integer(0))
    }

    /// The longest mic group's end, or zero.
    pub fn mic_end(&self) -> Seconds {
        self.mics
            .iter()
            .map(|mic| mic.duration)
            .max()
            .unwrap_or(Seconds::from_integer(0))
    }
}

/// Everything the planner reads: probe facts, groups, analysis and the log.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Inventory {
    /// Project revision at read time (never changed by this expert).
    pub revision: u64,
    /// Project frame rate.
    #[serde(default, with = "rational_ser::option")]
    pub fps: Option<Seconds>,
    /// Shoots, ordered by id.
    pub shoots: Vec<ShootInventory>,
    /// Pool assets no group references.
    pub ungrouped: Vec<AssetInventory>,
    /// Switcher-log summary, when a log was supplied.
    pub switcher: Option<super::switcher::SwitcherSummary>,
    /// Non-fatal observations.
    pub notes: Vec<String>,
}

impl Inventory {
    /// Every asset by id, including grouped parts and ungrouped pool entries.
    pub fn assets(&self) -> BTreeMap<u32, &AssetInventory> {
        let mut map = BTreeMap::new();
        for shoot in &self.shoots {
            for camera in &shoot.cameras {
                for part in &camera.parts {
                    map.insert(part.asset, &part.asset_info);
                }
            }
            for mic in &shoot.mics {
                for part in &mic.parts {
                    map.insert(part.asset, &part.asset_info);
                }
            }
        }
        for asset in &self.ungrouped {
            map.insert(asset.id, asset);
        }
        map
    }
}
