//! OpenTimelineIO (`.otio`) export — pure, no processes.
//!
//! The output targets DaVinci Resolve's native OTIO import: a `Timeline.1`
//! containing a `Stack.1` of `Track.1`s, `Clip.2`s with external `file://`
//! media references and `Gap.1`s. All times are `RationalTime.1` at the
//! sequence frame rate; exact rational model times cross to floating-point
//! OTIO values through one boundary helper.
//!
//! Timeline tracks/segments, their effects and marker annotations that
//! Resolve/OTIO cannot carry faithfully are typed [`LossyFeature`]s instead
//! of silent drops. Default export keeps the timeline shape and reports
//! warnings; `--strict` refuses the export. Notes/expectations (review
//! metadata) and sequence settings (canvas, fit, audio post, export preset)
//! are nile/Resolve project metadata, documented as not interchange content.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use thiserror::Error;

use crate::annotation::{Anchor, AnnotationKind};
use crate::project::Project;
use crate::time::{
    Seconds, checked_add, checked_frames_to_seconds, checked_mul, checked_sub, secs_f64,
};
use crate::timeline::{
    Clip, Effect, Segment, TrackKind, TransitionKind, TransitionSource, checked_source_span,
};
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
    /// 0-based model track index the item lives on; absent for sequence-level
    /// items such as marker annotations.
    pub track: Option<usize>,
    /// Segment/annotation id when the lossy item names one; absent for
    /// features that are not tied to one item.
    pub segment: Option<u32>,
    /// What could not be exported.
    pub kind: LossyKind,
}

/// Why a [`LossyFeature`] is lossy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LossyKind {
    /// A clip effect; `keyed` distinguishes static effects from keyframed ones.
    Effect {
        /// Effect kind (`crop`, `scale`, `offset`, `matte`, `image-matte`, `eq`, `lut`).
        kind: &'static str,
        /// Whether the effect carries keyframes.
        keyed: bool,
    },
    /// A text segment, exported as a same-length gap placeholder.
    Text,
    /// An adjustment layer, exported as a same-length lossy gap placeholder.
    Adjustment,
    /// A nested-sequence segment, exported as a same-length lossy gap
    /// placeholder. OTIO/Resolve has no sequence-reference-with-trim-window
    /// item and nested Stack/Track compositions are not mapped on import, so
    /// the trim window and child identity are deliberately lossy (strict
    /// refuses instead of silently flattening).
    NestedSequence,
    /// A transition that cannot map faithfully (FadeBlack, Dip, a black side, an
    /// edge/transition-only blend, or mismatched/non-contiguous neighbours),
    /// exported as a same-length gap placeholder.
    Transition,
    /// A marker annotation without a sequence point anchor (range or source
    /// anchored), so it cannot become a timeline marker.
    Marker,
    /// A track with `sync` disabled; OTIO has no sync flag to carry it.
    TrackSync,
    /// A clip in a linked group; OTIO has no link group to carry it.
    Link,
}

impl std::fmt::Display for LossyFeature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let where_ = self
            .track
            .map(|track| format!("track #{}: ", track + 1))
            .unwrap_or_default();
        match &self.kind {
            LossyKind::Effect { kind, keyed } => {
                let suffix = if *keyed { " (keyed)" } else { "" };
                if let Some(id) = self.segment {
                    write!(f, "{where_}clip #{id} effect {kind}{suffix} not exported")
                } else {
                    write!(f, "{where_}effect {kind}{suffix} not exported")
                }
            }
            LossyKind::Text => {
                if let Some(id) = self.segment {
                    write!(f, "{where_}text #{id} not exported (left as gap)")
                } else {
                    write!(f, "{where_}text not exported (left as gap)")
                }
            }
            LossyKind::Adjustment => {
                if let Some(id) = self.segment {
                    write!(f, "{where_}adjustment #{id} not exported (left as gap)")
                } else {
                    write!(f, "{where_}adjustment not exported (left as gap)")
                }
            }
            LossyKind::NestedSequence => {
                if let Some(id) = self.segment {
                    write!(
                        f,
                        "{where_}nested sequence #{id} not exported (left as gap)"
                    )
                } else {
                    write!(f, "{where_}nested sequence not exported (left as gap)")
                }
            }
            LossyKind::Transition => {
                if let Some(id) = self.segment {
                    write!(f, "{where_}transition #{id} not exported (left as gap)")
                } else {
                    write!(f, "{where_}transition not exported (left as gap)")
                }
            }
            LossyKind::Marker => {
                if let Some(id) = self.segment {
                    write!(f, "{where_}marker annotation #{id} not exported")
                } else {
                    write!(f, "{where_}marker annotation not exported")
                }
            }
            LossyKind::TrackSync => write!(f, "{where_}track sync off not exported"),
            LossyKind::Link => {
                if let Some(id) = self.segment {
                    write!(f, "{where_}clip #{id} link group not exported")
                } else {
                    write!(f, "{where_}clip link group not exported")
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
    /// A relative asset path needs an absolute media base directory.
    #[error("media base {} must be absolute to resolve relative asset paths", .0.display())]
    RelativeBase(PathBuf),
    /// Strict mode refused one or more lossy mappings.
    #[error("OTIO export refused: {}", format_lossy(.0))]
    Lossy(Vec<LossyFeature>),
    /// JSON encoding failed (should not happen for constructed values).
    #[error("OTIO JSON encoding failed: {0}")]
    Json(String),
    /// Extending a clip for a mapped transition overflowed exact time.
    #[error("clip #{0} time arithmetic overflowed while mapping its transition")]
    TimeOverflow(u32),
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

/// Per-asset media origins: exact seconds from each file's zero frame to its
/// first frame, i.e. the embedded start timecode as time. Resolve compares
/// `available_range`/`source_range` target timecodes with the file's embedded
/// timecode, so media with a non-zero start timecode must carry this offset
/// or Resolve drops the link as "no overlap". Absent assets default to zero.
pub type MediaOrigins = BTreeMap<u32, Seconds>;

/// Export one sequence of `project` with zero media origins, as for media
/// without an embedded start timecode. Relative asset paths resolve against
/// `media_base`; the project is never mutated.
pub fn export(
    project: &Project,
    sequence: u32,
    media_base: &Path,
    options: &OtioExportOptions,
) -> Result<OtioExport, OtioExportError> {
    export_with_origins(project, sequence, media_base, options, &MediaOrigins::new())
}

/// Export one sequence of `project` with each asset's embedded start
/// timecode in `origins` (see [`MediaOrigins`]). Relative asset paths resolve
/// against `media_base`; the project is never mutated.
pub fn export_with_origins(
    project: &Project,
    sequence: u32,
    media_base: &Path,
    options: &OtioExportOptions,
    origins: &MediaOrigins,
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
        if !track.sync {
            lossy.push(LossyFeature {
                track: Some(ti),
                segment: None,
                kind: LossyKind::TrackSync,
            });
        }
        let items = track_items(
            project,
            ti,
            track.kind,
            &track.segments,
            media_base,
            origins,
            fps,
            &mut lossy,
            &mut clip_count,
        )?;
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
    let mut markers = Vec::new();
    for annotation in project
        .annotations
        .iter()
        .filter(|annotation| annotation.sequence == seq.id)
    {
        if let AnnotationKind::Marker { text } = &annotation.kind {
            match &annotation.anchor {
                Anchor::Sequence { time } => {
                    markers.push(marker_json(text.as_deref(), *time, fps));
                }
                Anchor::Source { .. } | Anchor::Timeline { .. } => lossy.push(LossyFeature {
                    track: None,
                    segment: Some(annotation.id),
                    kind: LossyKind::Marker,
                }),
            }
        }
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
            "markers": markers,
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

/// One mapped clip-to-clip dissolve: its whole-frame offset split and the
/// right neighbour's source in-point shift.
#[derive(Debug, Clone, Copy)]
struct MappedTransition {
    in_offset: Seconds,
    out_offset: Seconds,
    right_head_source: Seconds,
    left_media_end: Seconds,
}

/// Emit one track's children, merging `Dissolve` transitions into their two
/// clip neighbours as an OTIO `Transition.1` when the model continuity is
/// exact; every other transition keeps its typed-lossy same-length gap.
#[allow(clippy::too_many_arguments)]
fn track_items(
    project: &Project,
    ti: usize,
    kind: TrackKind,
    segments: &[Segment],
    media_base: &Path,
    origins: &MediaOrigins,
    fps: Seconds,
    lossy: &mut Vec<LossyFeature>,
    clip_count: &mut usize,
) -> Result<Vec<Value>, OtioExportError> {
    let mapped: Vec<Option<MappedTransition>> = (0..segments.len())
        .map(|at| map_transition(kind, segments, at, fps))
        .collect();
    let mut items = Vec::new();
    let mut i = 0usize;
    while i < segments.len() {
        match &segments[i] {
            Segment::Gap(gap) => {
                items.push(gap_json(gap.duration, fps));
                i += 1;
            }
            Segment::Clip(clip) => {
                *clip_count += 1;
                if clip.link.is_some() {
                    lossy.push(LossyFeature {
                        track: Some(ti),
                        segment: Some(clip.id),
                        kind: LossyKind::Link,
                    });
                }
                for effect in &clip.effects {
                    lossy.push(LossyFeature {
                        track: Some(ti),
                        segment: Some(clip.id),
                        kind: effect_lossy(effect),
                    });
                }
                let head = i.checked_sub(1).and_then(|prev| mapped[prev]);
                let tail = mapped.get(i + 1).copied().flatten();
                items.push(clip_json(
                    project, clip, media_base, origins, fps, head, tail,
                )?);
                if let Some(transition) = tail {
                    items.push(transition_json(transition, fps));
                    i += 2;
                } else {
                    i += 1;
                }
            }
            Segment::Text(text) => {
                lossy.push(LossyFeature {
                    track: Some(ti),
                    segment: Some(text.id),
                    kind: LossyKind::Text,
                });
                items.push(gap_json(text.duration, fps));
                i += 1;
            }
            Segment::Adjustment(adjustment) => {
                lossy.push(LossyFeature {
                    track: Some(ti),
                    segment: Some(adjustment.id),
                    kind: LossyKind::Adjustment,
                });
                items.push(gap_json(adjustment.duration, fps));
                i += 1;
            }
            Segment::Sequence(nested) => {
                lossy.push(LossyFeature {
                    track: Some(ti),
                    segment: Some(nested.id),
                    kind: LossyKind::NestedSequence,
                });
                items.push(gap_json(nested.duration(), fps));
                i += 1;
            }
            Segment::Transition(tr) => {
                // A mapped transition is emitted with its left clip above and
                // skipped with that clip's `i += 2`.
                debug_assert!(mapped[i].is_none());
                lossy.push(LossyFeature {
                    track: Some(ti),
                    segment: Some(tr.id),
                    kind: LossyKind::Transition,
                });
                items.push(gap_json(tr.dur, fps));
                i += 1;
            }
        }
    }
    Ok(items)
}

/// Decide whether a model transition can become a faithful standard OTIO
/// transition. Only a video-track `Dissolve` between two immediate clip
/// neighbours whose own source ranges and rates are exactly the transition's
/// two sides (with copied effects) and a whole-frame duration qualify.
fn map_transition(
    kind: TrackKind,
    segments: &[Segment],
    at: usize,
    fps: Seconds,
) -> Option<MappedTransition> {
    if kind != TrackKind::Video {
        return None;
    }
    let Segment::Transition(tr) = segments.get(at)? else {
        return None;
    };
    if tr.kind != TransitionKind::Dissolve {
        return None;
    }
    let Segment::Clip(left) = segments.get(at.checked_sub(1)?)? else {
        return None;
    };
    let Segment::Clip(right) = segments.get(at.checked_add(1)?)? else {
        return None;
    };
    let (
        TransitionSource::Clip {
            asset: a_asset,
            src_in: a_in,
            src_out: a_out,
            effects: a_effects,
            ..
        },
        TransitionSource::Clip {
            asset: b_asset,
            src_in: b_in,
            src_out: b_out,
            effects: b_effects,
            ..
        },
    ) = (&tr.a, &tr.b)
    else {
        return None;
    };
    let zero = Seconds::from_integer(0);
    if left.asset != *a_asset
        || right.asset != *b_asset
        || left.asset_out != *a_in
        || right.asset_in != *b_out
        || left.effects != *a_effects
        || right.effects != *b_effects
        || left.asset_in < zero
        || *a_in < zero
        || *b_in < zero
    {
        return None;
    }
    let frames = transition_frames(tr.dur, fps)?;
    let in_frames = frames / 2;
    let out_frames = frames - in_frames;
    let in_offset = checked_frames_to_seconds(in_frames, fps)?;
    let out_offset = checked_frames_to_seconds(out_frames, fps)?;
    let a_span = checked_sub(a_out, a_in)?;
    let b_span = checked_sub(b_out, b_in)?;
    if a_span <= zero || b_span <= zero {
        return None;
    }
    let a_rate = tr.a.checked_rate(tr.dur)?;
    let b_rate = tr.b.checked_rate(tr.dur)?;
    if left.speed != a_rate || right.speed != b_rate {
        return None;
    }
    let right_head_source = checked_source_span(out_offset, b_rate)?;
    let right_start = checked_sub(&right.asset_in, &right_head_source)?;
    if right_start < zero {
        return None;
    }
    Some(MappedTransition {
        in_offset,
        out_offset,
        right_head_source,
        left_media_end: *a_out,
    })
}

/// Whole positive frame count of a transition duration at `fps`.
fn transition_frames(dur: Seconds, fps: Seconds) -> Option<i64> {
    let frames = checked_mul(&dur, &fps)?;
    (*frames.denom() == 1 && *frames.numer() > 0).then_some(*frames.numer())
}

fn transition_json(transition: MappedTransition, fps: Seconds) -> Value {
    json!({
        "OTIO_SCHEMA": "Transition.1",
        "name": "Cross Dissolve",
        "metadata": {},
        "transition_type": "SMPTE_Dissolve",
        "in_offset": rational_time(transition.in_offset, fps),
        "out_offset": rational_time(transition.out_offset, fps),
    })
}

fn marker_json(title: Option<&str>, time: Seconds, fps: Seconds) -> Value {
    json!({
        "OTIO_SCHEMA": "Marker.2",
        "name": title.unwrap_or_default(),
        "color": "BLUE",
        "metadata": {},
        "marked_range": time_range(time, Seconds::from_integer(0), fps),
    })
}

fn effect_lossy(effect: &Effect) -> LossyKind {
    let (kind, keyed) = match effect {
        Effect::Crop { keys, .. } => ("crop", !keys.is_empty()),
        Effect::Scale { keys, .. } => ("scale", !keys.is_empty()),
        Effect::Offset { keys, .. } => ("offset", !keys.is_empty()),
        Effect::Matte { keys, .. } => ("matte", !keys.is_empty()),
        Effect::ImageMatte { keys, .. } => ("image-matte", !keys.is_empty()),
        Effect::Eq { keys, .. } => ("eq", !keys.is_empty()),
        Effect::Lut { keys, .. } => ("lut", !keys.is_empty()),
    };
    LossyKind::Effect { kind, keyed }
}

fn clip_json(
    project: &Project,
    clip: &Clip,
    media_base: &Path,
    origins: &MediaOrigins,
    fps: Seconds,
    head: Option<MappedTransition>,
    tail: Option<MappedTransition>,
) -> Result<Value, OtioExportError> {
    let asset = project
        .asset(clip.asset)
        .ok_or(OtioExportError::AssetNotFound(clip.asset))?;
    let abs = if asset.path.is_absolute() {
        asset.path.clone()
    } else {
        if !media_base.is_absolute() {
            return Err(OtioExportError::RelativeBase(media_base.to_path_buf()));
        }
        media_base.join(&asset.path)
    };
    let url = file_url(&abs);
    let name = abs
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| format!("clip-{}", clip.id));
    // OTIO's `source_range.duration` is the clip's timeline span; Resolve
    // applies `LinearTimeWarp.time_scalar` to the media read within it. The
    // source in-point stays in media seconds and the available range is the
    // media length (slow clips may legitimately run longer than it).
    let zero = Seconds::from_integer(0);
    let base = clip
        .checked_duration()
        .ok_or(OtioExportError::TimeOverflow(clip.id))?;
    let head_tl = head.map_or(zero, |m| m.out_offset);
    let tail_tl = tail.map_or(zero, |m| m.in_offset);
    let duration = checked_add(
        &checked_add(&base, &head_tl).ok_or(OtioExportError::TimeOverflow(clip.id))?,
        &tail_tl,
    )
    .ok_or(OtioExportError::TimeOverflow(clip.id))?;
    let origin = origins.get(&asset.id).copied().unwrap_or(zero);
    let source_offset = checked_sub(&clip.asset_in, &head.map_or(zero, |m| m.right_head_source))
        .ok_or(OtioExportError::TimeOverflow(clip.id))?;
    let source_start =
        checked_add(&origin, &source_offset).ok_or(OtioExportError::TimeOverflow(clip.id))?;
    let mut available = asset
        .duration()
        .unwrap_or(clip.asset_out)
        .max(clip.asset_out);
    // A mapped tail dissolve reads the rest of its outgoing side as Resolve's
    // post-roll handle; duration-less media (stills) must expose that handle
    // in `available_range` too.
    if let Some(transition) = tail {
        available = available.max(transition.left_media_end);
    }
    let source_range = time_range(source_start, duration, fps);
    let available_range = time_range(origin, available, fps);
    let effects = if clip.speed == Seconds::from_integer(1) {
        Vec::new()
    } else {
        vec![time_warp_effect(clip.speed)]
    };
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
        "effects": effects,
        "markers": [],
    }))
}

fn time_warp_effect(speed: Seconds) -> Value {
    json!({
        "OTIO_SCHEMA": "LinearTimeWarp.1",
        "name": "LinearTimeWarp",
        "effect_name": "LinearTimeWarp",
        "time_scalar": secs_f64(&speed),
        "metadata": {},
    })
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

/// Absolute/relative filesystem path → `file://` URL with the raw path bytes.
/// Resolve 21.0.2 does not percent-decode `%XX` in `target_url` (its own
/// export writes raw paths) and cancels the whole import when it sees one, so
/// spaces, unicode and reserved characters stay verbatim.
fn file_url(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy())
}

#[cfg(test)]
mod tests;
