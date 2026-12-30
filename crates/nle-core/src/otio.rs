//! OpenTimelineIO (`.otio`) import — pure, no processes.
//!
//! Kdenlive (25.04+) exports its timeline as OTIO: a `Timeline` whose
//! `tracks` `Stack` holds `Track`s of `Clip`s and `Gap`s. Each `Clip`
//! carries an `ExternalReference` (`target_url`) and a `source_range`.
//!
//! **Rate conforms and timewarps.** Kdenlive does *not* emit a
//! `LinearTimeWarp` when it plays a clip at a different rate than its media
//! — it writes the clip's `source_range` in *project* frames and the media
//! reference's `available_range` in the *media* rate, so the conform factor
//! is `source_rate / media_rate` and the timeline start maps into media
//! seconds by that factor (1:1 when the rates agree). A timecode-absolute
//! `available_range.start_time` is the media origin: the clip's source start
//! is measured from it, so the importer subtracts it to recover nile's
//! media-relative `asset_in`. Standard OTIO adds a
//! `LinearTimeWarp.1` `time_scalar` for playback speed; the model speed is
//! `conform * time_scalar`, `source_range.duration` is the timeline span,
//! and the media seconds consumed are `duration * speed`.
//!
//! Parsing walks `serde_json::Value` rather than deriving structs because
//! OTIO's `OTIO_SCHEMA` tags are versioned (`Clip.1`, `Clip.2`, …);
//! dispatching on the schema *name* (the part before the `.`) stays
//! readable across versions instead of breaking on a version bump.

use std::path::{Path, PathBuf};

use serde_json::Value;
use thiserror::Error;

use crate::time::{Seconds, checked_add, checked_div, checked_mul, checked_sub};
use crate::timeline::checked_source_time;
use crate::timeline::{
    Clip, Gap, Segment, Timeline, Track, TrackKind, Transition, TransitionKind, TransitionSource,
};

/// Why an OTIO document could not be parsed.
#[derive(Debug, Error, PartialEq)]
pub enum OtioError {
    /// The file is not valid JSON.
    #[error("not valid JSON: {0}")]
    Json(String),
    /// The root object is not an OTIO `Timeline`.
    #[error("not an OpenTimelineIO Timeline (found {0:?})")]
    NotTimeline(String),
    /// The timeline has no tracks.
    #[error("timeline has no tracks")]
    NoTracks,
    /// The timeline has no video track.
    #[error("timeline has no video track")]
    NoVideo,
    /// A track or item is structurally invalid.
    #[error("track {track}: malformed {what}")]
    Malformed {
        /// 0-based track index.
        track: usize,
        /// What was malformed.
        what: String,
    },
    /// A clip has no media reference path.
    #[error("clip {name:?}: missing a media reference path")]
    MissingUrl {
        /// The clip's name.
        name: String,
    },
    /// A clip has no `source_range`.
    #[error("clip {name:?}: missing a source range")]
    MissingRange {
        /// The clip's name.
        name: String,
    },
    /// A clip/range rate is non-positive or not representable exactly.
    #[error("clip {name:?}: an unrepresentable or non-positive rate")]
    BadRate {
        /// The clip's name.
        name: String,
    },
    /// A clip's source range starts before the media reference's available
    /// range, so it has no media-relative start in nile.
    #[error("clip {name:?}: source_range starts before available_range")]
    SourceBeforeAvailable {
        /// The clip's name.
        name: String,
    },
}

/// One track of the imported document.
#[derive(Debug, Clone, PartialEq)]
pub struct OtioTrack {
    /// Picture or sound.
    pub kind: TrackKind,
    /// `enabled: false` in OTIO becomes a muted nile track.
    pub muted: bool,
    /// The track's items, in playback order.
    pub items: Vec<OtioItem>,
}

/// A track item: a clip, a gap or a supported transition.
#[derive(Debug, Clone, PartialEq)]
pub enum OtioItem {
    /// A media clip.
    Clip(OtioClip),
    /// Empty space of the given length in seconds.
    Gap(Seconds),
    /// A clip-to-clip `SMPTE_Dissolve` between its two neighbours.
    Transition(OtioTransition),
}

/// A supported OTIO transition's two overlap lengths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtioTransition {
    /// Outgoing overlap in timeline seconds (`in_offset`).
    pub in_offset: Seconds,
    /// Incoming overlap in timeline seconds (`out_offset`).
    pub out_offset: Seconds,
}

/// A clip's source range in media seconds, plus the rate factor Kdenlive
/// baked into the conform (`1` when the rates agree).
#[derive(Debug, Clone, PartialEq)]
pub struct OtioClip {
    /// The clip's display name.
    pub name: String,
    /// Path of the referenced media file (percent-decoded for `file://` URLs).
    pub path: PathBuf,
    /// The referenced path before percent-decoding, so Resolve's raw `file://`
    /// spellings (including literal `%XX` filenames) also resolve.
    pub raw_path: PathBuf,
    /// Source in-point in media seconds.
    pub asset_in: Seconds,
    /// Source out-point in media seconds.
    pub asset_out: Seconds,
    /// Playback rate in nile's `Clip.speed` sense: the Kdenlive conform
    /// (`source_rate / media_rate`) multiplied by any `LinearTimeWarp`
    /// `time_scalar`. `source_range.duration` is the timeline span, so the
    /// media span is `duration * speed`.
    pub speed: Seconds,
    /// The media reference's `available_range` normalized to media-relative
    /// `(0, duration)` seconds when declared; transition handles are checked
    /// against it.
    pub available: Option<(Seconds, Seconds)>,
}

/// A sequence point marker read from the timeline's top-level Stack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtioMarker {
    /// Marker/chapter title; an empty OTIO name is a bare marker (`None`).
    pub name: Option<String>,
    /// Absolute sequence time in seconds.
    pub time: Seconds,
}

/// A parsed `.otio`, before media resolution.
#[derive(Debug, Clone, PartialEq)]
pub struct OtioDoc {
    /// `name` of the OTIO timeline, if present.
    pub title: Option<String>,
    /// The timeline's frame rate.
    pub fps: Seconds,
    /// Its tracks, in order.
    pub tracks: Vec<OtioTrack>,
    /// Zero-duration Stack markers, in document order.
    pub markers: Vec<OtioMarker>,
    /// Non-fatal notes: skipped transitions/nesting/unknown items/markers.
    pub warnings: Vec<String>,
}

/// The schema *name* of an OTIO object (`"Clip.2"` → `"Clip"`).
fn schema(v: &Value) -> String {
    v.get("OTIO_SCHEMA")
        .and_then(Value::as_str)
        .map(|s| s.split('.').next().unwrap_or(s).to_string())
        .unwrap_or_default()
}

/// A JSON float → exact `Seconds`, via continued fractions.
fn secs_of(v: f64) -> Option<Seconds> {
    v.is_finite()
        .then(|| Seconds::approximate_float(v))
        .flatten()
}

/// A `RationalTime` object → seconds (`value / rate`).
fn time_seconds(v: &Value) -> Option<Seconds> {
    let value = v.get("value")?.as_f64()?;
    let rate = v.get("rate")?.as_f64()?;
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    checked_div(&secs_of(value)?, &secs_of(rate)?)
}

/// A `RationalTime`'s `rate` field → `Seconds`.
fn time_rate(v: &Value) -> Option<Seconds> {
    let rate = v.get("rate")?.as_f64()?;
    if !rate.is_finite() || rate <= 0.0 {
        return None;
    }
    secs_of(rate)
}

/// A `TimeRange`'s rate (from its `duration`, else `start_time`).
fn range_rate(r: &Value) -> Option<Seconds> {
    r.get("duration")
        .and_then(time_rate)
        .or_else(|| r.get("start_time").and_then(time_rate))
}

/// Parse OTIO text into an [`OtioDoc`].
pub fn parse(input: &str) -> Result<OtioDoc, OtioError> {
    let root: Value = serde_json::from_str(input).map_err(|e| OtioError::Json(e.to_string()))?;
    let sch = schema(&root);
    if sch != "Timeline" {
        return Err(OtioError::NotTimeline(sch));
    }
    let title = root
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let children = root
        .get("tracks")
        .and_then(|t| t.get("children"))
        .and_then(Value::as_array)
        .ok_or(OtioError::NoTracks)?;

    let fps = infer_fps(children).unwrap_or_else(|| Seconds::from_integer(24));

    let mut warnings = Vec::new();
    let markers = parse_markers(&root, &mut warnings);
    let mut tracks = Vec::new();
    for (ti, t) in children.iter().enumerate() {
        let kind = match t.get("kind").and_then(Value::as_str) {
            Some("Video") => TrackKind::Video,
            Some("Audio") => TrackKind::Audio,
            Some(other) => {
                warnings.push(format!("track {ti}: unsupported kind {other:?} — skipped"));
                continue;
            }
            None => {
                warnings.push(format!("track {ti}: no kind — skipped"));
                continue;
            }
        };
        let muted = !t.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let items = track_items(t, ti, kind, &mut warnings)?;
        if items.is_empty() {
            // Kdenlive exports its unused tracks too. An empty track carries no
            // edit, so skip it rather than litter the timeline with empty rows
            // (and a later re-import re-adding them). Not a silent *content*
            // drop: there is nothing in it.
            continue;
        }
        tracks.push(OtioTrack { kind, muted, items });
    }
    if tracks.iter().all(|t| t.kind != TrackKind::Video) {
        return Err(OtioError::NoVideo);
    }
    Ok(OtioDoc {
        title,
        fps,
        tracks,
        markers,
        warnings,
    })
}

/// The project frame rate: the first track/clip `source_range` rate.
fn infer_fps(tracks: &[Value]) -> Option<Seconds> {
    for t in tracks {
        if let Some(r) = t
            .get("source_range")
            .filter(|v| !v.is_null())
            .and_then(range_rate)
        {
            return Some(r);
        }
        let empty = Vec::new();
        let children = t
            .get("children")
            .and_then(Value::as_array)
            .unwrap_or(&empty);
        for ch in children {
            if schema(ch) == "Clip"
                && let Some(r) = ch.get("source_range").and_then(range_rate)
            {
                return Some(r);
            }
        }
    }
    None
}

fn track_items(
    t: &Value,
    ti: usize,
    kind: TrackKind,
    warnings: &mut Vec<String>,
) -> Result<Vec<OtioItem>, OtioError> {
    let mut raw = Vec::new();
    let empty = Vec::new();
    let children = t
        .get("children")
        .and_then(Value::as_array)
        .unwrap_or(&empty);
    for ch in children {
        match schema(ch).as_str() {
            "Gap" => {
                let d = ch
                    .get("source_range")
                    .and_then(|sr| sr.get("duration"))
                    .and_then(time_seconds)
                    .ok_or_else(|| OtioError::Malformed {
                        track: ti,
                        what: "gap without a source range".into(),
                    })?;
                raw.push(OtioItem::Gap(d));
            }
            "Clip" => {
                let clip = parse_clip(ch)?;
                if clip.asset_out <= clip.asset_in {
                    warnings.push(format!(
                        "track {ti}: clip {:?} has non-positive duration — skipped",
                        clip.name
                    ));
                    continue;
                }
                // LinearTimeWarp is the standard speed effect and is parsed
                // into `speed`; any other time effect is unsupported and must
                // warn instead of silently playing at the wrong rate.
                let ignored: Vec<String> = ch
                    .get("effects")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(schema)
                    .filter(|name| name != "LinearTimeWarp")
                    .collect();
                if !ignored.is_empty() {
                    warnings.push(format!(
                        "track {ti}: clip {:?} effects ignored ({})",
                        clip.name,
                        ignored.join(", ")
                    ));
                }
                raw.push(OtioItem::Clip(clip));
            }
            "Transition" => match parse_transition(ch) {
                Some(tr) if kind == TrackKind::Video => raw.push(OtioItem::Transition(tr)),
                Some(_) => warnings.push(format!(
                    "track {ti}: transition skipped (video tracks only)"
                )),
                None => warnings.push(format!(
                    "track {ti}: transition {:?} skipped (only SMPTE_Dissolve with offsets is supported)",
                    ch.get("name").and_then(Value::as_str).unwrap_or_default()
                )),
            },
            "Stack" | "Track" => warnings.push(format!(
                "track {ti}: nested {schema} skipped",
                schema = schema(ch)
            )),
            other => warnings.push(format!("track {ti}: {other} skipped")),
        }
    }
    let mut keep = vec![true; raw.len()];
    for i in 0..raw.len() {
        let OtioItem::Transition(tr) = &raw[i] else {
            continue;
        };
        let left = i.checked_sub(1).and_then(|j| raw.get(j));
        let right = raw.get(i + 1);
        let (Some(OtioItem::Clip(left)), Some(OtioItem::Clip(right))) = (left, right) else {
            warnings.push(format!(
                "track {ti}: transition skipped (needs adjacent clip neighbours)"
            ));
            keep[i] = false;
            continue;
        };
        if let Err(reason) = map_dissolve(left, right, tr) {
            warnings.push(format!(
                "track {ti}: transition between {:?}/{:?} skipped ({reason})",
                left.name, right.name
            ));
            keep[i] = false;
        }
    }
    drop_transitions_for_short_clips(&raw, &mut keep, ti, warnings);
    Ok(raw
        .into_iter()
        .zip(keep)
        .filter_map(|(item, keep)| keep.then_some(item))
        .collect())
}

/// A clip touched by transitions on both ends must still have a positive
/// visible span after both overlaps are removed; otherwise drop its
/// transitions and keep the parsed clips.
fn drop_transitions_for_short_clips(
    raw: &[OtioItem],
    keep: &mut [bool],
    ti: usize,
    warnings: &mut Vec<String>,
) {
    for i in 0..raw.len() {
        let OtioItem::Clip(clip) = &raw[i] else {
            continue;
        };
        let prev = if i > 0 && keep[i - 1] {
            match &raw[i - 1] {
                OtioItem::Transition(tr) => Some(tr),
                _ => None,
            }
        } else {
            None
        };
        let next = if i + 1 < raw.len() && keep[i + 1] {
            match &raw[i + 1] {
                OtioItem::Transition(tr) => Some(tr),
                _ => None,
            }
        } else {
            None
        };
        if (prev.is_some() || next.is_some()) && clip_visible_range(clip, prev, next).is_none() {
            warnings.push(format!(
                "track {ti}: clip {:?} too short for adjacent transitions; transitions skipped",
                clip.name
            ));
            if i > 0 && matches!(raw[i - 1], OtioItem::Transition(_)) {
                keep[i - 1] = false;
            }
            if i + 1 < raw.len() && matches!(raw[i + 1], OtioItem::Transition(_)) {
                keep[i + 1] = false;
            }
        }
    }
}

/// Parse a standard clip-to-clip dissolve; unknown types and malformed
/// offsets return `None` so the caller can warn and skip the transition.
fn parse_transition(ch: &Value) -> Option<OtioTransition> {
    if ch.get("transition_type").and_then(Value::as_str) != Some("SMPTE_Dissolve") {
        return None;
    }
    let in_offset = ch.get("in_offset").and_then(time_seconds)?;
    let out_offset = ch.get("out_offset").and_then(time_seconds)?;
    let zero = Seconds::from_integer(0);
    if in_offset < zero || out_offset < zero {
        return None;
    }
    let total = checked_add(&in_offset, &out_offset)?;
    (total > zero).then_some(OtioTransition {
        in_offset,
        out_offset,
    })
}

/// Parse zero-duration `Marker.2` entries from the timeline's `tracks` Stack.
fn parse_markers(root: &Value, warnings: &mut Vec<String>) -> Vec<OtioMarker> {
    let Some(list) = root
        .get("tracks")
        .and_then(|t| t.get("markers"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let zero = Seconds::from_integer(0);
    let mut markers = Vec::new();
    for (i, m) in list.iter().enumerate() {
        if schema(m) != "Marker" {
            warnings.push(format!(
                "marker {i}: unsupported schema {:?} skipped",
                m.get("OTIO_SCHEMA").and_then(Value::as_str).unwrap_or("?")
            ));
            continue;
        }
        let name = m
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        let range = m.get("marked_range").filter(|v| !v.is_null());
        let start = range
            .and_then(|r| r.get("start_time"))
            .and_then(time_seconds);
        let dur = range.and_then(|r| r.get("duration")).and_then(time_seconds);
        let (Some(time), Some(dur)) = (start, dur) else {
            warnings.push(format!(
                "marker {i} ({name:?}): missing marked_range skipped"
            ));
            continue;
        };
        if time < zero {
            warnings.push(format!("marker {i} ({name:?}): negative time skipped"));
            continue;
        }
        if dur != zero {
            warnings.push(format!(
                "marker {i} ({name:?}): non-zero duration skipped (point markers only)"
            ));
            continue;
        }
        markers.push(OtioMarker {
            name: (!name.is_empty()).then_some(name),
            time,
        });
    }
    markers
}

fn parse_clip(ch: &Value) -> Result<OtioClip, OtioError> {
    let name = ch
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let sr = ch
        .get("source_range")
        .filter(|v| !v.is_null())
        .ok_or_else(|| OtioError::MissingRange { name: name.clone() })?;
    let start = sr.get("start_time").and_then(time_seconds);
    let dur = sr.get("duration").and_then(time_seconds);
    let (start, dur) = match (start, dur) {
        (Some(s), Some(d)) => (s, d),
        _ => return Err(OtioError::MissingRange { name }),
    };

    let src_rate = range_rate(sr).unwrap_or_else(|| Seconds::from_integer(1));
    let (url, media_rate, available) = media_reference(ch, &name)?;
    let url = url.ok_or_else(|| OtioError::MissingUrl { name: name.clone() })?;
    // No media reference rate: treat the source as already at the project rate.
    let media_rate = media_rate.unwrap_or(src_rate);
    let bad = || OtioError::BadRate { name: name.clone() };
    let conform = checked_div(&src_rate, &media_rate)
        .filter(|speed| *speed > Seconds::from_integer(0))
        .ok_or_else(bad)?;
    let zero = Seconds::from_integer(0);
    let raw_in = checked_source_time(zero, conform, start).ok_or_else(bad)?;
    // Resolve-compatible OTIO ranges are timecode-absolute: the available
    // range starts at the file's embedded timecode and the clip's source range
    // shares that origin. nile's clip ranges are media-relative, so subtract
    // the origin (and normalize the available range to zero) before building.
    let origin = available.map_or(zero, |(start, _)| start);
    let asset_in = if available.is_some() {
        if raw_in < origin {
            return Err(OtioError::SourceBeforeAvailable { name });
        }
        checked_sub(&raw_in, &origin).ok_or_else(bad)?
    } else {
        raw_in
    };
    let available = match available {
        Some((avail_start, avail_end)) => {
            let len = checked_sub(&avail_end, &avail_start).ok_or_else(bad)?;
            Some((zero, len))
        }
        None => None,
    };
    // Standard OTIO speed is a LinearTimeWarp time_scalar; multiply any
    // Kdenlive-style conform with it so both layouts round-trip.
    let mut speed = conform;
    if let Some(effects) = ch.get("effects").and_then(Value::as_array) {
        for effect in effects {
            if schema(effect) != "LinearTimeWarp" {
                continue;
            }
            let scalar = effect
                .get("time_scalar")
                .and_then(Value::as_f64)
                .and_then(secs_of)
                .filter(|scalar| *scalar > zero)
                .ok_or_else(bad)?;
            speed = checked_mul(&speed, &scalar).ok_or_else(bad)?;
        }
    }
    // `source_range.duration` is the timeline span; speed sets how much media
    // it reads. Scaling the duration by `speed` keeps the clip's timeline
    // duration at `dur` for conform, timewarp and both together.
    let media_span = checked_mul(&dur, &speed).ok_or_else(bad)?;
    let asset_out = checked_add(&asset_in, &media_span).ok_or_else(bad)?;

    let (path, raw_path) = url_path_variants(&url);
    Ok(OtioClip {
        path,
        raw_path,
        name,
        // Start is in project time; scale into media seconds; the duration
        // above already accounts for playback speed.
        asset_in,
        asset_out,
        speed,
        available,
    })
}

/// Pull `(target_url, media_rate)` out of a clip's media reference. Handles
/// both the `Clip.2` `media_references` map and the `Clip.1` singular form.
type MediaRef = (Option<String>, Option<Seconds>, Option<(Seconds, Seconds)>);

fn media_reference(ch: &Value, name: &str) -> Result<MediaRef, OtioError> {
    let mr = ch
        .get("media_references")
        .and_then(Value::as_object)
        .and_then(|m| m.get("DEFAULT_MEDIA").or_else(|| m.values().next()))
        .or_else(|| ch.get("media_reference").filter(|v| !v.is_null()));
    let Some(mr) = mr else {
        return Ok((None, None, None));
    };
    if schema(mr) != "ExternalReference" {
        return Ok((None, None, None));
    }
    let url = mr
        .get("target_url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.is_empty());
    let mut available = None;
    let rate = match mr.get("available_range").filter(|v| !v.is_null()) {
        Some(ar) => {
            let dur_declared = ar.get("duration").and_then(|d| d.get("rate")).is_some();
            let start_declared = ar.get("start_time").and_then(|s| s.get("rate")).is_some();
            let dur = ar.get("duration").and_then(time_rate);
            let start = ar.get("start_time").and_then(time_rate);
            if (dur_declared && dur.is_none()) || (start_declared && start.is_none()) {
                return Err(OtioError::BadRate {
                    name: name.to_string(),
                });
            }
            if let (Some(d), Some(st)) = (
                ar.get("duration").and_then(time_seconds),
                ar.get("start_time").and_then(time_seconds),
            ) {
                if let Some(end) = checked_add(&st, &d) {
                    available = Some((st, end));
                }
            } else if let Some(d) = ar.get("duration").and_then(time_seconds) {
                let zero = Seconds::from_integer(0);
                if let Some(end) = checked_add(&zero, &d) {
                    available = Some((zero, end));
                }
            }
            match dur {
                Some(rate) => Some(rate),
                // A declared-but-invalid duration rate is refused even when the
                // start rate is valid; `range_rate` would otherwise hide it.
                None if dur_declared => {
                    return Err(OtioError::BadRate {
                        name: name.to_string(),
                    });
                }
                None => match (start, start_declared) {
                    (Some(rate), _) => Some(rate),
                    (None, true) => {
                        return Err(OtioError::BadRate {
                            name: name.to_string(),
                        });
                    }
                    (None, false) => None,
                },
            }
        }
        None => None,
    };
    Ok((url, rate, available))
}

/// `(percent-decoded path, raw path)` for a `file://` URL or plain path.
fn url_path_variants(url: &str) -> (PathBuf, PathBuf) {
    match url.strip_prefix("file://") {
        Some(rest) => {
            let rest = rest.strip_prefix("localhost").unwrap_or(rest);
            (PathBuf::from(percent_decode(rest)), PathBuf::from(rest))
        }
        None => {
            let path = PathBuf::from(url);
            (path.clone(), path)
        }
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2]))
        {
            out.push(hi * 16 + lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        b'A'..=b'F' => Some(c - b'A' + 10),
        _ => None,
    }
}

/// The visible range of a clip after neighbouring transitions take their
/// head/tail overlaps off the exported range; `None` when non-positive or
/// arithmetic overflows.
fn clip_visible_range(
    clip: &OtioClip,
    prev: Option<&OtioTransition>,
    next: Option<&OtioTransition>,
) -> Option<(Seconds, Seconds)> {
    let zero = Seconds::from_integer(0);
    let head = match prev {
        Some(tr) => checked_mul(&tr.out_offset, &clip.speed)?,
        None => zero,
    };
    let tail = match next {
        Some(tr) => checked_mul(&tr.in_offset, &clip.speed)?,
        None => zero,
    };
    let start = checked_add(&clip.asset_in, &head)?;
    let end = checked_sub(&clip.asset_out, &tail)?;
    (end > start).then_some((start, end))
}

/// Validate the media handles needed by a dissolve between two parsed clips.
fn map_dissolve(
    left: &OtioClip,
    right: &OtioClip,
    tr: &OtioTransition,
) -> Result<(), &'static str> {
    let zero = Seconds::from_integer(0);
    let (left_avail_in, left_avail_out) = left.available.ok_or("missing available range")?;
    let (right_avail_in, right_avail_out) = right.available.ok_or("missing available range")?;
    let dur = checked_add(&tr.in_offset, &tr.out_offset).ok_or("offset overflow")?;
    if dur <= zero {
        return Err("non-positive duration");
    }
    let in_left = checked_mul(&tr.in_offset, &left.speed).ok_or("overflow")?;
    let left_out = checked_sub(&left.asset_out, &in_left).ok_or("overflow")?;
    if left.asset_in < left_avail_in || left_out < left_avail_in {
        return Err("left side before available range");
    }
    let a_span = checked_mul(&dur, &left.speed).ok_or("overflow")?;
    let a_src_out = checked_add(&left_out, &a_span).ok_or("overflow")?;
    if a_src_out > left_avail_out {
        return Err("left side past available range");
    }
    let out_right = checked_mul(&tr.out_offset, &right.speed).ok_or("overflow")?;
    let right_in = checked_add(&right.asset_in, &out_right).ok_or("overflow")?;
    if right_in > right_avail_out || right.asset_out > right_avail_out {
        return Err("right side past available range");
    }
    let b_span = checked_mul(&dur, &right.speed).ok_or("overflow")?;
    let b_src_in = checked_sub(&right_in, &b_span).ok_or("overflow")?;
    if b_src_in < zero || b_src_in < right_avail_in {
        return Err("right side before available range");
    }
    Ok(())
}

/// The resolved spans of a mapped dissolve for `build`.
struct DissolveBuild {
    dur: Seconds,
    a_src_in: Seconds,
    a_src_out: Seconds,
    b_src_in: Seconds,
    b_src_out: Seconds,
}

fn dissolve_parts(
    left: &OtioClip,
    right: &OtioClip,
    tr: &OtioTransition,
    prev: Option<&OtioTransition>,
    after: Option<&OtioTransition>,
) -> Option<DissolveBuild> {
    map_dissolve(left, right, tr).ok()?;
    let (_, left_out) = clip_visible_range(left, prev, Some(tr))?;
    let (right_in, _) = clip_visible_range(right, Some(tr), after)?;
    let dur = checked_add(&tr.in_offset, &tr.out_offset)?;
    let a_span = checked_mul(&dur, &left.speed)?;
    let b_span = checked_mul(&dur, &right.speed)?;
    Some(DissolveBuild {
        dur,
        a_src_in: left_out,
        a_src_out: checked_add(&left_out, &a_span)?,
        b_src_in: checked_sub(&right_in, &b_span)?,
        b_src_out: right_in,
    })
}

/// Why an OTIO document could not be turned into a timeline.
#[derive(Debug, Error, PartialEq)]
pub enum BuildError {
    /// No pooled asset matches the clip's path.
    #[error("clip {name:?}: no pooled asset matches its path")]
    Unresolved {
        /// The clip's name.
        name: String,
    },
}

/// Turn a parsed document into a [`Timeline`]. `resolve` maps a clip's
/// decoded source path to a pooled asset id (the caller owns the pool).
pub fn build(
    doc: &OtioDoc,
    resolve: &dyn Fn(&Path) -> Option<u32>,
) -> Result<Timeline, BuildError> {
    build_resolved(doc, &|clip| resolve(&clip.path))
}

/// [`build`] with the whole [`OtioClip`] passed to the resolver, so callers
/// can distinguish a raw `%XX` spelling from its percent-decoded variant.
pub fn build_resolved(
    doc: &OtioDoc,
    resolve: &dyn Fn(&OtioClip) -> Option<u32>,
) -> Result<Timeline, BuildError> {
    let mut next_id = 1u32;
    let mut take_id = || {
        let id = next_id;
        next_id += 1;
        id
    };
    let mut tracks = Vec::new();
    for t in &doc.tracks {
        let mut segments = Vec::new();
        let mut i = 0usize;
        while i < t.items.len() {
            match &t.items[i] {
                OtioItem::Gap(d) => {
                    segments.push(Segment::Gap(Gap { duration: *d }));
                    i += 1;
                }
                OtioItem::Clip(c) => {
                    let asset = resolve(c).ok_or_else(|| BuildError::Unresolved {
                        name: c.name.clone(),
                    })?;
                    let video = t.kind == TrackKind::Video;
                    let prev = if i > 0 && video {
                        match &t.items[i - 1] {
                            OtioItem::Transition(tr) => Some(tr),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let next_tr = if video {
                        match t.items.get(i + 1) {
                            Some(OtioItem::Transition(tr)) => Some(tr),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let visible = if prev.is_none() && next_tr.is_none() {
                        Some((c.asset_in, c.asset_out))
                    } else {
                        clip_visible_range(c, prev, next_tr)
                    };
                    let Some((left_in, left_out)) = visible else {
                        i += 1;
                        continue;
                    };
                    let left_id = take_id();
                    segments.push(Segment::Clip(Clip {
                        id: left_id,
                        asset,
                        asset_in: left_in,
                        asset_out: left_out,
                        speed: c.speed,
                        effects: Vec::new(),
                        link: None,
                    }));
                    let after = if video {
                        match t.items.get(i + 3) {
                            Some(OtioItem::Transition(after)) => Some(after),
                            _ => None,
                        }
                    } else {
                        None
                    };
                    let mapped = match (next_tr, t.items.get(i + 2)) {
                        (Some(tr), Some(OtioItem::Clip(right))) => {
                            dissolve_parts(c, right, tr, prev, after).map(|m| (right, m))
                        }
                        _ => None,
                    };
                    if let Some((right, m)) = mapped {
                        let right_asset = resolve(right).ok_or_else(|| BuildError::Unresolved {
                            name: right.name.clone(),
                        })?;
                        let tr_id = take_id();
                        segments.push(Segment::Transition(Transition {
                            id: tr_id,
                            dur: m.dur,
                            kind: TransitionKind::Dissolve,
                            a: TransitionSource::Clip {
                                asset,
                                src_in: m.a_src_in,
                                src_out: m.a_src_out,
                                effects: Vec::new(),
                                owner: None,
                            },
                            b: TransitionSource::Clip {
                                asset: right_asset,
                                src_in: m.b_src_in,
                                src_out: m.b_src_out,
                                effects: Vec::new(),
                                owner: None,
                            },
                        }));
                        // The right clip is emitted by the next loop pass.
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                OtioItem::Transition(_) => i += 1,
            }
        }
        tracks.push(Track {
            kind: t.kind,
            muted: t.muted,
            sync: true,
            segments,
        });
    }
    Ok(Timeline { tracks })
}

#[cfg(test)]
mod tests;
