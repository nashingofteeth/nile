//! OpenTimelineIO (`.otio`) export — pure, no processes.
//!
//! The output targets DaVinci Resolve's native OTIO import: a `Timeline.1`
//! containing a `Stack.1` of `Track.1`s, `Clip.2`s with external `file://`
//! media references and `Gap.1`s. All times are `RationalTime.1` at the
//! sequence frame rate; exact rational model times cross to floating-point
//! OTIO values through one boundary helper.
//!
//! Anything nile can express that Resolve/OTIO cannot carry faithfully is a
//! typed [`LossyFeature`] instead of a silent drop. Default export keeps the
//! timeline shape and reports warnings; `--strict` refuses the export.

use std::path::Path;

use serde_json::{Value, json};
use thiserror::Error;

use crate::project::Project;
use crate::time::{Seconds, checked_mul, format_seconds, secs_f64};
use crate::timeline::{Clip, Effect, Segment, TrackKind};
use serde_json::Number;

/// Export options for [`export`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct OtioExportOptions {
    /// Refuse with [`OtioExportError::Lossy`] when any feature cannot be
    /// represented faithfully instead of writing a lossy document.
    pub strict: bool,
}

/// One nile item whose OTIO/Resolve mapping is lossy or unavailable.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LossyFeature {
    /// 0-based model track index the item lives on.
    pub track: usize,
    /// Segment id when the lossy item is a clip/text/transition; absent for
    /// features that are not tied to one segment.
    pub segment: Option<u32>,
    /// What could not be exported.
    pub kind: LossyKind,
}

/// Why a [`LossyFeature`] is lossy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LossyKind {
    /// A clip effect; `keyed` distinguishes static effects from keyframed ones.
    Effect {
        /// Effect kind (`crop`, `scale`, `offset`, `eq`, `lut`).
        kind: &'static str,
        /// Whether the effect carries keyframes.
        keyed: bool,
    },
    /// A text segment, exported as a same-length gap placeholder.
    Text,
    /// A transition segment, exported as a same-length gap placeholder.
    Transition,
    /// A clip rate other than 1×, exported at 1× in slice 1.
    Speed {
        /// The model's rational playback rate.
        rate: Seconds,
    },
}

impl std::fmt::Display for LossyFeature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let track = self.track + 1;
        match &self.kind {
            LossyKind::Effect { kind, keyed } => {
                let suffix = if *keyed { " (keyed)" } else { "" };
                if let Some(id) = self.segment {
                    write!(
                        f,
                        "track #{track}: clip #{id} effect {kind}{suffix} not exported"
                    )
                } else {
                    write!(f, "track #{track}: effect {kind}{suffix} not exported")
                }
            }
            LossyKind::Text => {
                if let Some(id) = self.segment {
                    write!(f, "track #{track}: text #{id} not exported (left as gap)")
                } else {
                    write!(f, "track #{track}: text not exported (left as gap)")
                }
            }
            LossyKind::Transition => {
                if let Some(id) = self.segment {
                    write!(
                        f,
                        "track #{track}: transition #{id} not exported (left as gap)"
                    )
                } else {
                    write!(f, "track #{track}: transition not exported (left as gap)")
                }
            }
            LossyKind::Speed { rate } => {
                if let Some(id) = self.segment {
                    write!(
                        f,
                        "track #{track}: clip #{id} speed {}× not exported (plays at 1×)",
                        format_seconds(rate)
                    )
                } else {
                    write!(
                        f,
                        "track #{track}: speed {}× not exported (plays at 1×)",
                        format_seconds(rate)
                    )
                }
            }
        }
    }
}

/// Why an OTIO export could not be produced.
#[derive(Debug, Error, PartialEq)]
pub enum OtioExportError {
    /// The requested sequence id does not exist in the project.
    #[error("sequence #{0} not found")]
    SequenceNotFound(u32),
    /// The sequence has no frame rate, so OTIO's rational times have no rate.
    #[error("sequence #{0} has no frame rate; import/add media first")]
    NoFps(u32),
    /// A clip references an asset id that is not in the pool.
    #[error("clip #{0} references an asset not in the pool")]
    AssetNotFound(u32),
    /// Strict mode refused one or more lossy mappings.
    #[error("OTIO export refused: {}", format_lossy(.0))]
    Lossy(Vec<LossyFeature>),
    /// JSON encoding failed (should not happen for constructed values).
    #[error("OTIO JSON encoding failed: {0}")]
    Json(String),
}

fn format_lossy(features: &[LossyFeature]) -> String {
    features
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("; ")
}

/// A finished OTIO export.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtioExport {
    /// Pretty-printed OTIO JSON with a trailing newline.
    pub json: String,
    /// Every lossy mapping encountered, in track/segment order.
    pub lossy: Vec<LossyFeature>,
    /// Number of tracks written.
    pub track_count: usize,
    /// Number of media clips written.
    pub clip_count: usize,
}

/// Export one sequence of `project` as a Resolve-compatible OTIO JSON
/// document. Relative asset paths resolve against `media_base`; the project
/// is never mutated.
pub fn export(
    project: &Project,
    sequence: u32,
    media_base: &Path,
    options: &OtioExportOptions,
) -> Result<OtioExport, OtioExportError> {
    let seq = project
        .sequence(sequence)
        .ok_or(OtioExportError::SequenceNotFound(sequence))?;
    let fps = seq.fps.ok_or(OtioExportError::NoFps(seq.id))?;
    let mut lossy = Vec::new();
    let mut clip_count = 0;
    let ordered_tracks: Vec<usize> = (0..seq.timeline.tracks.len())
        .filter(|&i| seq.timeline.tracks[i].kind == TrackKind::Video)
        .chain(
            (0..seq.timeline.tracks.len())
                .filter(|&i| seq.timeline.tracks[i].kind != TrackKind::Video),
        )
        .collect();
    let mut children = Vec::with_capacity(ordered_tracks.len());
    let (mut video_no, mut audio_no) = (0usize, 0usize);
    for &ti in &ordered_tracks {
        let track = &seq.timeline.tracks[ti];
        let name = match track.kind {
            TrackKind::Video => {
                video_no += 1;
                format!("V{video_no}")
            }
            TrackKind::Audio => {
                audio_no += 1;
                format!("A{audio_no}")
            }
        };
        let mut items = Vec::new();
        for segment in &track.segments {
            if matches!(segment, Segment::Clip(_)) {
                clip_count += 1;
            }
            items.push(segment_json(
                project, ti, segment, media_base, fps, &mut lossy,
            )?);
        }
        children.push(json!({
            "OTIO_SCHEMA": "Track.1",
            "name": name,
            "kind": match track.kind {
                TrackKind::Video => "Video",
                TrackKind::Audio => "Audio",
            },
            "enabled": !track.muted,
            "metadata": {},
            "source_range": null,
            "effects": [],
            "children": items,
        }));
    }
    if options.strict && !lossy.is_empty() {
        return Err(OtioExportError::Lossy(lossy));
    }
    let name = if seq.name.is_empty() {
        format!("Sequence {}", seq.id)
    } else {
        seq.name.clone()
    };
    let doc = json!({
        "OTIO_SCHEMA": "Timeline.1",
        "name": name,
        "global_start_time": rational_time(Seconds::from_integer(0), fps),
        "metadata": {},
        "tracks": {
            "OTIO_SCHEMA": "Stack.1",
            "name": "tracks",
            "metadata": {},
            "source_range": null,
            "effects": [],
            "children": children,
        },
    });
    let mut json =
        serde_json::to_string_pretty(&doc).map_err(|e| OtioExportError::Json(e.to_string()))?;
    json.push('\n');
    Ok(OtioExport {
        json,
        lossy,
        track_count: ordered_tracks.len(),
        clip_count,
    })
}

fn segment_json(
    project: &Project,
    ti: usize,
    segment: &Segment,
    media_base: &Path,
    fps: Seconds,
    lossy: &mut Vec<LossyFeature>,
) -> Result<Value, OtioExportError> {
    match segment {
        Segment::Gap(gap) => Ok(gap_json(gap.duration, fps)),
        Segment::Clip(clip) => {
            for effect in &clip.effects {
                lossy.push(LossyFeature {
                    track: ti,
                    segment: Some(clip.id),
                    kind: effect_lossy(effect),
                });
            }
            if clip.speed != Seconds::from_integer(1) {
                lossy.push(LossyFeature {
                    track: ti,
                    segment: Some(clip.id),
                    kind: LossyKind::Speed { rate: clip.speed },
                });
            }
            clip_json(project, clip, media_base, fps)
        }
        Segment::Text(text) => {
            lossy.push(LossyFeature {
                track: ti,
                segment: Some(text.id),
                kind: LossyKind::Text,
            });
            Ok(gap_json(text.duration, fps))
        }
        Segment::Transition(tr) => {
            lossy.push(LossyFeature {
                track: ti,
                segment: Some(tr.id),
                kind: LossyKind::Transition,
            });
            Ok(gap_json(tr.dur, fps))
        }
    }
}

fn effect_lossy(effect: &Effect) -> LossyKind {
    let (kind, keyed) = match effect {
        Effect::Crop { keys, .. } => ("crop", !keys.is_empty()),
        Effect::Scale { keys, .. } => ("scale", !keys.is_empty()),
        Effect::Offset { keys, .. } => ("offset", !keys.is_empty()),
        Effect::Eq { keys, .. } => ("eq", !keys.is_empty()),
        Effect::Lut { keys, .. } => ("lut", !keys.is_empty()),
    };
    LossyKind::Effect { kind, keyed }
}

fn clip_json(
    project: &Project,
    clip: &Clip,
    media_base: &Path,
    fps: Seconds,
) -> Result<Value, OtioExportError> {
    let asset = project
        .asset(clip.asset)
        .ok_or(OtioExportError::AssetNotFound(clip.asset))?;
    let abs = if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        media_base.join(&asset.path)
    };
    let url = file_url(&abs);
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("clip-{}", clip.id));
    // Slice 1 writes the timeline duration at 1×; speed lossy warnings already
    // name the rate, and slice 2 upgrades this to LinearTimeWarp.
    let duration = clip.duration();
    let available = asset
        .duration()
        .unwrap_or(clip.asset_out)
        .max(clip.asset_out);
    let source_range = time_range(clip.asset_in, duration, fps);
    let available_range = time_range(Seconds::from_integer(0), available, fps);
    Ok(json!({
        "OTIO_SCHEMA": "Clip.2",
        "name": name,
        "enabled": true,
        "source_range": source_range,
        "media_references": {
            "DEFAULT_MEDIA": {
                "OTIO_SCHEMA": "ExternalReference.1",
                "name": name,
                "target_url": url,
                "available_range": available_range,
                "available_image_bounds": null,
                "metadata": {},
            }
        },
        "active_media_reference_key": "DEFAULT_MEDIA",
        "metadata": {},
        "effects": [],
        "markers": [],
    }))
}

fn gap_json(duration: Seconds, fps: Seconds) -> Value {
    json!({
        "OTIO_SCHEMA": "Gap.1",
        "name": "gap",
        "enabled": true,
        "source_range": time_range(Seconds::from_integer(0), duration, fps),
        "metadata": {},
        "effects": [],
        "markers": [],
    })
}

fn time_range(start: Seconds, duration: Seconds, fps: Seconds) -> Value {
    let start = rational_time(start, fps);
    let duration = rational_time(duration, fps);
    json!({
        "OTIO_SCHEMA": "TimeRange.1",
        "start_time": start,
        "duration": duration,
    })
}

/// One model `Seconds` boundary: emit a whole frame count as an integer when
/// exact, otherwise a float in frames; `rate` is the sequence fps. This is
/// the only place exact model time becomes OTIO floating-point values.
fn rational_time(t: Seconds, fps: Seconds) -> Value {
    let rate = secs_f64(&fps);
    let value = match checked_mul(&t, &fps) {
        Some(frames) if *frames.denom() == 1 => Value::Number(Number::from(*frames.numer())),
        Some(frames) => {
            Value::Number(Number::from_f64(secs_f64(&frames)).unwrap_or_else(|| Number::from(0)))
        }
        None => {
            Value::Number(Number::from_f64(secs_f64(&t) * rate).unwrap_or_else(|| Number::from(0)))
        }
    };
    json!({
        "OTIO_SCHEMA": "RationalTime.1",
        "rate": rate,
        "value": value,
    })
}

/// Absolute/relative filesystem path → `file://` URL with percent-encoded
/// bytes. Slashes stay literal; spaces, unicode and reserved characters are
/// UTF-8 percent-encoded.
fn file_url(path: &Path) -> String {
    let text = path.to_string_lossy();
    let mut out = String::from("file://");
    for byte in text.as_bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(*byte, b'-' | b'.' | b'_' | b'~' | b'/');
        if keep {
            out.push(*byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests;
