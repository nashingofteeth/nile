//! Pinned per-case camera corrections.
//!
//! `clipgen corrections` turns notes into hard source-time pins (camera /
//! "avoid cam N") or window trims (start/end cues). `plan --corrections`
//! trims the candidate and overlays the pins after the judge/backstops, so a
//! human note survives a re-plan and the re-render. Notes that resolve to no
//! correction stay visible as unresolved instead of being guessed.
//!
//! Camera pins, avoid-cam, source-window trims, cut-offs and crop nudges are
//! deterministic; a crop anchor pins the measured subject x at its note time
//! when a subject-box product is supplied.

use std::path::Path;

use nle_core::Project;
use serde::{Deserialize, Serialize};

use super::speakers::Side;
use crate::error::Error;

/// Whether a correction written for `sequence` applies while planning the
/// active source sequence.
///
/// Notes are authored on the delivered (derived) sequence, while a re-plan
/// derives from the root source sequence, so a derived sequence whose origin
/// chain reaches the active sequence shares the same show clock and applies.
pub(crate) fn sequence_applies(
    project: &Project,
    active: Option<u32>,
    sequence: Option<u32>,
) -> bool {
    let Some(id) = sequence else {
        return true;
    };
    if Some(id) == active {
        return true;
    }
    let Some(active) = active else {
        return false;
    };
    let mut current = project.sequence(id);
    for _ in 0..16 {
        let Some(sequence) = current else {
            return false;
        };
        match &sequence.origin {
            nle_core::SequenceOrigin::Root => return false,
            nle_core::SequenceOrigin::Derived { from, .. } if *from == active => return true,
            nle_core::SequenceOrigin::Derived { from, .. } => {
                current = project.sequence(*from);
            }
        }
    }
    false
}

/// One hard camera pin in source seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Pin {
    /// Source start (inclusive).
    pub start: f64,
    /// Source end (exclusive).
    pub end: f64,
    /// Camera number.
    pub cam: u32,
    /// Optional crop side for this shot (e.g. "cropped to left side person").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub crop_side: Option<Side>,
    /// Sequence the pin belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the pin, for provenance.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// One "avoid cam N" rule.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Avoid {
    /// Camera number to stay off.
    pub cam: u32,
    /// Sequence the rule belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the rule.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A source-window trim from a timing note.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Window {
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// New source start, when a note moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// New source end, when a note moved it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Sequence the window belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the window.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A cut-off line: extend the clip to the end of the spoken word at `at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Cutoff {
    /// Source time of the flag.
    pub at: f64,
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// Sequence the cutoff belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the cutoff.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A deterministic, source-windowed crop nudge from a crop note.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropAdjust {
    /// Scale of the crop window (1.0 is unchanged, 0.9 tighter).
    pub scale: f64,
    /// Horizontal shift as a fraction of the source width.
    pub shift_x: f64,
    /// Asset the note's containing shot belongs to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// Source start of the containing shot, when known.  `None` bounds are a
    /// legacy whole-candidate nudge.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Source end of the containing shot, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Sequence the nudge belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the nudge.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// A measured crop anchor: pin the crop to the subject at `at`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropAnchor {
    /// Source time of the note.
    pub at: f64,
    /// Asset the note's clock resolved to, when known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<u32>,
    /// Sequence the anchor belongs to; `None` applies globally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Case ids that produced the anchor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<String>,
}

/// The `corrections.json` document.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Corrections {
    /// Sequence of the last write; `None` was global. Entries carry their own
    /// sequence, so a merged file can hold several.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequence: Option<u32>,
    /// Camera pins, sorted by start.
    #[serde(default)]
    pub pins: Vec<Pin>,
    /// Cameras a note asked to stay off.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub avoid: Vec<Avoid>,
    /// Source-window trims, one per sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub windows: Vec<Window>,
    /// Cut-off lines to extend from the phrase end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cutoffs: Vec<Cutoff>,
    /// Crop nudges, one per sequence.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crops: Vec<CropAdjust>,
    /// Crop anchors measured from the subject boxes at a note time.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub crop_anchors: Vec<CropAnchor>,
    /// Note categories/ids with no deterministic correction.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unresolved: Vec<String>,
}

/// Read `corrections.json`.
pub fn read_corrections(path: &Path) -> Result<Corrections, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })
}

impl Corrections {
    /// Source times of the active sequence's crop anchors for one asset.
    pub fn crop_anchors_for(&self, active: Option<u32>, asset: u32) -> Vec<f64> {
        let mut out: Vec<f64> = self
            .crop_anchors
            .iter()
            .filter(|anchor| {
                anchor.asset.is_none_or(|value| value == asset)
                    && (anchor.sequence.is_none() || anchor.sequence == active)
            })
            .map(|anchor| anchor.at)
            .collect();
        out.sort_by(f64::total_cmp);
        out.dedup();
        out
    }

    /// Active sequence's crop nudges, ordered by source time.
    ///
    /// A correction written for a delivered sequence applies while
    /// re-planning its active source sequence; passing `asset` narrows to
    /// entries for that asset, `None` keeps every asset's shot entries.
    pub fn crop_adjusts_for(
        &self,
        project: &Project,
        active: Option<u32>,
        asset: Option<u32>,
    ) -> Vec<&CropAdjust> {
        let mut out: Vec<&CropAdjust> = self
            .crops
            .iter()
            .filter(|crop| {
                sequence_applies(project, active, crop.sequence)
                    && asset.is_none_or(|asset| crop.asset.is_none_or(|value| value == asset))
            })
            .collect();
        out.sort_by(|left, right| {
            left.start
                .unwrap_or(f64::NEG_INFINITY)
                .total_cmp(&right.start.unwrap_or(f64::NEG_INFINITY))
                .then_with(|| {
                    left.end
                        .unwrap_or(f64::INFINITY)
                        .total_cmp(&right.end.unwrap_or(f64::INFINITY))
                })
                .then_with(|| left.shift_x.total_cmp(&right.shift_x))
                .then_with(|| left.scale.total_cmp(&right.scale))
                .then_with(|| left.sources.cmp(&right.sources))
        });
        out
    }
}

#[path = "pins_adjust.rs"]
mod adjust;
#[path = "pins_build.rs"]
mod build;

pub use adjust::adjust_candidate;
pub(crate) use build::extend_corrections;
pub use build::{corrections_from_cases, corrections_from_cases_with_words, merge_corrections};

#[cfg(test)]
#[path = "pins_local_tests.rs"]
mod local_tests;
#[cfg(test)]
#[path = "pins_marker_tests.rs"]
mod marker_tests;
#[cfg(test)]
#[path = "pins_tests.rs"]
mod tests;
#[cfg(test)]
#[path = "window_tests.rs"]
mod window_tests;
