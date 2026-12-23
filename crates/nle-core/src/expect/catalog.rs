//! The small named expectation catalog and deterministic evaluator.
//!
//! Existing render checks keep their [`Expectation`] payloads; the catalog
//! names them beside standalone project/analysis checks (`clamp_invariants`,
//! `sync`, `duration`, `audio_levels`) so an expert can discover and evaluate
//! a bounded, repeatable set without inventing policy strings.

use serde::{Deserialize, Serialize};

use crate::analysis::{AnalysisStores, is_product_hash};
use crate::perceive::{MAX_SLICE_SECONDS, level_windows_in};
use crate::project::Project;
use crate::time::{Seconds, format_seconds, rational_ser};
use crate::timeline::TrackKind;

use super::{CheckResult, Expectation};

/// Catalog schema version.
pub const CATALOG_VERSION: u32 = 1;
/// Largest allowed audio threshold (millionths of full scale).
pub const MAX_AUDIO_LEVEL_MILLIONTHS: u32 = 1_000_000;

/// Where a catalog name is evaluated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogKind {
    /// Evaluated by `expectation.check` (project/analysis state).
    Standalone,
    /// An existing `Expectation` render check; attach it through intent or
    /// annotation expectations.
    ExistingCheck,
}

/// One named catalog entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogEntry {
    /// Wire name (`clamp_invariants`, `duration`, `cam`, ...).
    pub name: String,
    /// Standalone or an existing render check.
    pub kind: CatalogKind,
    /// The mapped mechanism/check (`project.invariants`, `cam`, ...).
    pub maps_to: String,
    /// Human description.
    pub description: String,
    /// Parameter names for the name.
    pub params: Vec<String>,
}

/// The catalog, deterministic order, owned for wire serialization.
pub fn catalog() -> Vec<CatalogEntry> {
    let entry =
        |name: &str, kind, maps_to: &str, description: &str, params: &[&str]| CatalogEntry {
            name: name.to_string(),
            kind,
            maps_to: maps_to.to_string(),
            description: description.to_string(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
        };
    let mut entries = vec![
        entry(
            "clamp_invariants",
            CatalogKind::Standalone,
            "project.invariants",
            "Project and edit invariants hold (media clamps, transitions, gaps, playheads).",
            &[],
        ),
        entry(
            "sync",
            CatalogKind::Standalone,
            "track.sync",
            "Every non-empty sync-enabled follower track ends with the master video track.",
            &[],
        ),
        entry(
            "duration",
            CatalogKind::Standalone,
            "timeline.duration",
            "The sequence timeline duration lies within optional exact min/max bounds.",
            &["min", "max"],
        ),
        entry(
            "audio_levels",
            CatalogKind::Standalone,
            "analysis.audio_levels",
            "All windows of a stored audio_levels product lie within RMS/peak bounds.",
            &[
                "product",
                "start",
                "duration",
                "min_rms_millionths",
                "max_rms_millionths",
                "min_peak_millionths",
                "max_peak_millionths",
            ],
        ),
    ];
    for expectation in [
        Expectation::Cam {
            asset: Some(0),
            group: None,
            tolerance_frames: 0,
        },
        Expectation::CropStable {
            max_move_pct_per_sec: 25.0,
            hold_size: true,
        },
        Expectation::WorkInFrame { margin_pct: 5.0 },
        Expectation::SubjectInFrame {
            product: "a1-0000000000000000".into(),
            asset: 0,
            label: "face".into(),
            subject_id: None,
            margin_pct: 5.0,
            min_confidence: 0.0,
            tolerance_frames: 0,
        },
        Expectation::WordsComplete {
            min_coverage: 1.0,
            transcript: None,
        },
        Expectation::Absent {
            asset: None,
            group: None,
            black: true,
            tolerance_frames: 0,
        },
        Expectation::NoSliver {
            min_frames: 2,
            asset: None,
        },
    ] {
        let name = expectation.name();
        entries.push(entry(
            name,
            CatalogKind::ExistingCheck,
            name,
            "Existing render expectation check (attach an anchored Expectation).",
            &[],
        ));
    }
    entries
}

/// A standalone catalog check request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "name", rename_all = "snake_case", deny_unknown_fields)]
pub enum CatalogCheck {
    /// Check `Project::invariants`.
    ClampInvariants,
    /// Check sync-enabled tracks against the master video track.
    Sync,
    /// Check the sequence timeline duration against exact bounds.
    Duration {
        /// Minimum inclusive duration; absent means unbounded below.
        #[serde(
            default,
            with = "rational_ser::opt",
            skip_serializing_if = "Option::is_none"
        )]
        min: Option<Seconds>,
        /// Maximum inclusive duration; absent means unbounded above.
        #[serde(
            default,
            with = "rational_ser::opt",
            skip_serializing_if = "Option::is_none"
        )]
        max: Option<Seconds>,
    },
    /// Check all windows of a stored `audio_levels` product.
    AudioLevels {
        /// Product address (`a1-…`).
        product: String,
        /// Optional source window start (default product start).
        #[serde(
            default,
            with = "rational_ser::opt",
            skip_serializing_if = "Option::is_none"
        )]
        start: Option<Seconds>,
        /// Optional source window length (default product end).
        #[serde(
            default,
            with = "rational_ser::opt",
            skip_serializing_if = "Option::is_none"
        )]
        duration: Option<Seconds>,
        /// Inclusive style lower RMS bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_rms_millionths: Option<u32>,
        /// Maximum RMS bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_rms_millionths: Option<u32>,
        /// Minimum peak bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        min_peak_millionths: Option<u32>,
        /// Maximum peak bound.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_peak_millionths: Option<u32>,
    },
}

impl CatalogCheck {
    /// The catalog name of this check.
    pub fn name(&self) -> &'static str {
        match self {
            Self::ClampInvariants => "clamp_invariants",
            Self::Sync => "sync",
            Self::Duration { .. } => "duration",
            Self::AudioLevels { .. } => "audio_levels",
        }
    }

    /// Refuse parameter combinations that cannot be evaluated.
    pub fn validate(&self) -> Result<(), String> {
        let zero = Seconds::from_integer(0);
        match self {
            Self::ClampInvariants | Self::Sync => Ok(()),
            Self::Duration { min, max } => {
                if min.is_none() && max.is_none() {
                    return Err("duration needs min and/or max".into());
                }
                if let Some(min) = min
                    && *min < zero
                {
                    return Err("duration min must not be negative".into());
                }
                if let Some(max) = max
                    && *max < zero
                {
                    return Err("duration max must not be negative".into());
                }
                if let (Some(min), Some(max)) = (min, max)
                    && min > max
                {
                    return Err("duration min must be <= max".into());
                }
                Ok(())
            }
            Self::AudioLevels {
                product,
                start,
                duration,
                min_rms_millionths,
                max_rms_millionths,
                min_peak_millionths,
                max_peak_millionths,
            } => {
                if !is_product_hash(product) {
                    return Err(format!(
                        "audio_levels product must be an a1-… hash: {product:?}"
                    ));
                }
                if let Some(start) = start
                    && *start < zero
                {
                    return Err("audio_levels start must not be negative".into());
                }
                if let Some(duration) = duration {
                    if *duration <= zero {
                        return Err("audio_levels duration must be positive".into());
                    }
                    if *duration > Seconds::from_integer(MAX_SLICE_SECONDS) {
                        return Err(format!(
                            "audio_levels duration exceeds {MAX_SLICE_SECONDS}s"
                        ));
                    }
                }
                let bounds = [
                    min_rms_millionths,
                    max_rms_millionths,
                    min_peak_millionths,
                    max_peak_millionths,
                ];
                if bounds.iter().all(|value| value.is_none()) {
                    return Err("audio_levels needs at least one RMS/peak bound".into());
                }
                for value in bounds.into_iter().flatten() {
                    if *value > MAX_AUDIO_LEVEL_MILLIONTHS {
                        return Err(format!(
                            "audio bound {value} exceeds {MAX_AUDIO_LEVEL_MILLIONTHS}"
                        ));
                    }
                }
                if let (Some(min), Some(max)) = (min_rms_millionths, max_rms_millionths)
                    && min > max
                {
                    return Err("audio min_rms_millionths must be <= max".into());
                }
                if let (Some(min), Some(max)) = (min_peak_millionths, max_peak_millionths)
                    && min > max
                {
                    return Err("audio min_peak_millionths must be <= max".into());
                }
                Ok(())
            }
        }
    }
}

/// One deterministic catalog check verdict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CatalogVerdict {
    /// Catalog check name.
    pub name: String,
    /// Pass, fail or unverifiable.
    pub result: CheckResult,
    /// Deterministic explanation/measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Evaluate one standalone catalog check against the live project/analysis.
pub fn evaluate_catalog(
    project: &Project,
    sequence: Option<u32>,
    check: &CatalogCheck,
    analysis: &AnalysisStores,
) -> Result<CatalogVerdict, String> {
    check.validate()?;
    let verdict = |result, detail: String| CatalogVerdict {
        name: check.name().to_string(),
        result,
        detail: Some(detail),
    };
    match check {
        CatalogCheck::ClampInvariants => Ok(match project.invariants() {
            Ok(()) => verdict(CheckResult::Pass, "project invariants hold".into()),
            Err(error) => verdict(CheckResult::Fail, format!("invariant failed: {error}")),
        }),
        CatalogCheck::Sync => {
            let id = resolve_sequence(project, sequence)?;
            let seq = project.sequence(id).expect("resolved sequence");
            let Some(master_index) = seq
                .timeline
                .tracks
                .iter()
                .position(|track| track.kind == TrackKind::Video)
            else {
                return Ok(verdict(
                    CheckResult::Unverifiable,
                    format!("sequence #{id} has no video track"),
                ));
            };
            let master_end = seq.timeline.tracks[master_index].end();
            let mut followers = 0usize;
            let mut mismatches = Vec::new();
            for (index, track) in seq.timeline.tracks.iter().enumerate() {
                if index == master_index || !track.sync || track.segments.is_empty() {
                    continue;
                }
                followers += 1;
                let end = track.end();
                if end != master_end {
                    mismatches.push(format!(
                        "track {index} ends {}s, master {}s",
                        format_seconds(&end),
                        format_seconds(&master_end)
                    ));
                }
            }
            if !mismatches.is_empty() {
                return Ok(verdict(CheckResult::Fail, mismatches.join("; ")));
            }
            Ok(verdict(
                CheckResult::Pass,
                format!(
                    "{followers} synced track(s) end with master {}s",
                    format_seconds(&master_end)
                ),
            ))
        }
        CatalogCheck::Duration { min, max } => {
            let id = resolve_sequence(project, sequence)?;
            let seq = project.sequence(id).expect("resolved sequence");
            let duration = seq.timeline.end();
            if let Some(min) = min
                && duration < *min
            {
                return Ok(verdict(
                    CheckResult::Fail,
                    format!(
                        "sequence #{id} duration {}s is below min {}s",
                        format_seconds(&duration),
                        format_seconds(min)
                    ),
                ));
            }
            if let Some(max) = max
                && duration > *max
            {
                return Ok(verdict(
                    CheckResult::Fail,
                    format!(
                        "sequence #{id} duration {}s is above max {}s",
                        format_seconds(&duration),
                        format_seconds(max)
                    ),
                ));
            }
            Ok(verdict(
                CheckResult::Pass,
                format!(
                    "sequence #{id} duration {}s is within bounds",
                    format_seconds(&duration)
                ),
            ))
        }
        CatalogCheck::AudioLevels {
            product,
            start,
            duration,
            min_rms_millionths,
            max_rms_millionths,
            min_peak_millionths,
            max_peak_millionths,
        } => {
            let product = match analysis.products.get(product) {
                Ok(product) => product,
                Err(error) => {
                    return Ok(verdict(
                        CheckResult::Unverifiable,
                        format!("audio product unavailable: {error}"),
                    ));
                }
            };
            let (_slice_start, _slice_end, windows) =
                match level_windows_in(&product, *start, *duration) {
                    Ok(found) => found,
                    Err(error) => return Ok(verdict(CheckResult::Unverifiable, error)),
                };
            if windows.is_empty() {
                return Ok(verdict(
                    CheckResult::Unverifiable,
                    "the audio slice has no windows".into(),
                ));
            }
            let mut min_rms = u32::MAX;
            let mut max_rms = 0u32;
            let mut min_peak = u32::MAX;
            let mut max_peak = 0u32;
            for (index, window) in windows.iter().enumerate() {
                let window_start = window.start;
                min_rms = min_rms.min(window.rms_millionths);
                max_rms = max_rms.max(window.rms_millionths);
                min_peak = min_peak.min(window.peak_millionths);
                max_peak = max_peak.max(window.peak_millionths);
                let violation = if let Some(min) = min_rms_millionths
                    && window.rms_millionths < *min
                {
                    Some(format!(
                        "window {index} @{}s rms {} < {min}",
                        format_seconds(&window_start),
                        window.rms_millionths
                    ))
                } else if let Some(max) = max_rms_millionths
                    && window.rms_millionths > *max
                {
                    Some(format!(
                        "window {index} @{}s rms {} > {max}",
                        format_seconds(&window_start),
                        window.rms_millionths
                    ))
                } else if let Some(min) = min_peak_millionths
                    && window.peak_millionths < *min
                {
                    Some(format!(
                        "window {index} @{}s peak {} < {min}",
                        format_seconds(&window_start),
                        window.peak_millionths
                    ))
                } else if let Some(max) = max_peak_millionths
                    && window.peak_millionths > *max
                {
                    Some(format!(
                        "window {index} @{}s peak {} > {max}",
                        format_seconds(&window_start),
                        window.peak_millionths
                    ))
                } else {
                    None
                };
                if let Some(detail) = violation {
                    return Ok(verdict(CheckResult::Fail, detail));
                }
            }
            Ok(verdict(
                CheckResult::Pass,
                format!(
                    "{} window(s) within bounds (rms {min_rms}..{max_rms}, peak {min_peak}..{max_peak})",
                    windows.len()
                ),
            ))
        }
    }
}

fn resolve_sequence(project: &Project, sequence: Option<u32>) -> Result<u32, String> {
    match sequence {
        Some(id) if project.sequence(id).is_some() => Ok(id),
        Some(id) => Err(format!("sequence #{id} not found")),
        None => Ok(project.active_id()),
    }
}
