//! ATEM upstream-key DVE state: cumulative state changes into on-air spans.
//!
//! `upstreamKeys` entries are partial updates (`onAir`, `xPosPercent`, …);
//! the log only names fields that changed. This module folds them into a
//! state per keyer and emits each on-air span with its transform samples, so
//! import can build one overlay clip per span and key its scale/offset.

use std::collections::BTreeMap;

use serde::Deserialize;

use super::{Record, frames};
use crate::time::Seconds;

/// One ATEM DVE transform sample: the raw `*Percent` values in the log.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DveTransform {
    /// `xSizePercent` (1.0 = 100%).
    pub x_size: f64,
    /// `ySizePercent` (1.0 = 100%).
    pub y_size: f64,
    /// `xPosPercent`; positive moves the picture right.
    pub x_pos: f64,
    /// `yPosPercent`; positive moves the picture up (ATEM screen axes).
    pub y_pos: f64,
}

impl Default for DveTransform {
    fn default() -> Self {
        Self {
            x_size: 1.0,
            y_size: 1.0,
            x_pos: 0.0,
            y_pos: 0.0,
        }
    }
}

/// One transform change inside an overlay span, in absolute session frames.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DveSample {
    /// Session clock frame of the change.
    pub frames: i64,
    /// The transform after applying this update.
    pub transform: DveTransform,
}

/// One continuous interval where an upstream keyer is on air.
#[derive(Debug, Clone, PartialEq)]
pub struct DveOverlay {
    /// Upstream keyer index (`_index_`).
    pub key: u32,
    /// The keyer's current `keyType` (`DVE`, `Luma`, …).
    pub key_type: String,
    /// The keyer's current `fillSource` index.
    pub fill_source: u32,
    /// First frame on air (session clock).
    pub start: i64,
    /// Exclusive off-air frame (session clock).
    pub end: i64,
    /// Transform at `start`, then every change while on air.
    pub samples: Vec<DveSample>,
    /// True when the session had no explicit program off-air and this span
    /// remained on air at the end of the log; the importer extends `end` to
    /// the open part's media/manifest tail.
    pub open_tail: bool,
}

/// A partial `mixEffectBlocks[].upstreamKeys[]` update.
#[derive(Debug, Clone, Default, Deserialize)]
pub(super) struct KeyUpdate {
    #[serde(rename = "_index_")]
    index: Option<u32>,
    #[serde(rename = "keyType")]
    key_type: Option<String>,
    #[serde(rename = "onAir")]
    on_air: Option<bool>,
    #[serde(rename = "fillSource")]
    fill_source: Option<u32>,
    #[serde(rename = "xSizePercent")]
    x_size: Option<f64>,
    #[serde(rename = "ySizePercent")]
    y_size: Option<f64>,
    #[serde(rename = "xPosPercent")]
    x_pos: Option<f64>,
    #[serde(rename = "yPosPercent")]
    y_pos: Option<f64>,
}

#[derive(Debug, Clone)]
struct KeyState {
    key_type: String,
    on_air: bool,
    fill_source: u32,
    transform: DveTransform,
}

impl Default for KeyState {
    fn default() -> Self {
        Self {
            key_type: "Luma".into(),
            on_air: false,
            fill_source: 0,
            transform: DveTransform::default(),
        }
    }
}

impl KeyState {
    fn apply(&mut self, update: &KeyUpdate) {
        if let Some(key_type) = &update.key_type {
            self.key_type = key_type.clone();
        }
        if let Some(on_air) = update.on_air {
            self.on_air = on_air;
        }
        if let Some(fill_source) = update.fill_source {
            self.fill_source = fill_source;
        }
        if let Some(v) = update.x_size {
            self.transform.x_size = v;
        }
        if let Some(v) = update.y_size {
            self.transform.y_size = v;
        }
        if let Some(v) = update.x_pos {
            self.transform.x_pos = v;
        }
        if let Some(v) = update.y_pos {
            self.transform.y_pos = v;
        }
    }
}

struct Open {
    key_type: String,
    fill_source: u32,
    start: i64,
    samples: Vec<DveSample>,
}

/// Fold a session's records into on-air upstream-key spans.
pub(super) fn parse(
    records: &[Record],
    session_start: i64,
    session_end: Option<i64>,
    fps: Seconds,
) -> Vec<DveOverlay> {
    let mut states: BTreeMap<u32, KeyState> = BTreeMap::new();
    let mut open: BTreeMap<u32, Open> = BTreeMap::new();
    let mut overlays = Vec::new();
    let mut last_frame = session_start;
    for record in records {
        let frame = record
            .master
            .as_deref()
            .and_then(|tc| frames(Some(tc), fps))
            .unwrap_or(last_frame);
        if session_end.is_some_and(|end| frame > end) {
            continue;
        }
        last_frame = frame;
        let Some(mix) = record.mix.as_ref().and_then(|m| m.first()) else {
            continue;
        };
        let Some(updates) = mix.upstream_keys.as_deref() else {
            continue;
        };
        for update in updates {
            let index = update.index.unwrap_or(0);
            let state = states.entry(index).or_default();
            state.apply(update);
            let transform = state.transform;
            let split = open.get(&index).is_some_and(|span| {
                !state.on_air
                    || span.key_type != state.key_type
                    || span.fill_source != state.fill_source
            });
            if split
                && let Some(span) = open.remove(&index)
                && frame > span.start
            {
                overlays.push(DveOverlay {
                    key: index,
                    key_type: span.key_type,
                    fill_source: span.fill_source,
                    start: span.start,
                    end: frame,
                    samples: span.samples,
                    open_tail: false,
                });
            }
            if state.on_air {
                match open.get_mut(&index) {
                    Some(span) => {
                        if span.samples.last().map(|s| s.transform) != Some(transform) {
                            push_sample(&mut span.samples, frame, transform);
                        }
                    }
                    None => {
                        open.insert(
                            index,
                            Open {
                                key_type: state.key_type.clone(),
                                fill_source: state.fill_source,
                                start: frame,
                                samples: vec![DveSample {
                                    frames: frame,
                                    transform,
                                }],
                            },
                        );
                    }
                }
            }
        }
    }
    let end = session_end.unwrap_or(last_frame);
    let open_tail = session_end.is_none();
    for (index, span) in open {
        if open_tail || end > span.start {
            overlays.push(DveOverlay {
                key: index,
                key_type: span.key_type,
                fill_source: span.fill_source,
                start: span.start,
                end: end.max(span.start),
                samples: span.samples,
                open_tail,
            });
        }
    }
    overlays.sort_by_key(|o| (o.start, o.end, o.key));
    overlays
}

/// Append a sample, replacing a same-frame predecessor so multiple partial
/// updates at one timecode leave one state snapshot.
fn push_sample(samples: &mut Vec<DveSample>, frame: i64, transform: DveTransform) {
    if let Some(last) = samples.last_mut()
        && last.frames == frame
    {
        last.transform = transform;
        return;
    }
    samples.push(DveSample {
        frames: frame,
        transform,
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atem::parse_log;

    fn header() -> String {
        r#"{"version":1,"masterTimecode":"00:00:00:00","videoMode":"1080p24","mixEffectBlocks":[{"source":0,"upstreamKeys":[{"keyType":"Luma","onAir":false,"fillSource":12,"xSizePercent":1.5,"ySizePercent":1.5,"xPosPercent":0.0,"yPosPercent":0.0,"_index_":0}]}],"sources":[{"_index_":0,"name":"Camera 1","file":"CAM 1 01.mp4","startTimecode":"00:00:00:00"}]}"#.into()
    }

    fn update(tc: &str, fields: &str) -> String {
        format!(r#"{{"masterTimecode":"{tc}","mixEffectBlocks":[{{"upstreamKeys":[{fields}]}}]}}"#)
    }

    #[test]
    fn folds_upstream_key_updates_into_on_air_spans() {
        let text = [
            header(),
            update(
                "00:00:00:12",
                r#"{"keyType":"DVE","fillSource":2,"isFlyKey":true,"_index_":0}"#,
            ),
            update("00:00:01:00", r#"{"onAir":true,"_index_":0}"#),
            update("00:00:02:00", r#"{"xPosPercent":-1.0,"_index_":0}"#),
            update(
                "00:00:03:00",
                r#"{"xSizePercent":1.6,"ySizePercent":1.6,"yPosPercent":0.5,"_index_":0}"#,
            ),
            update("00:00:04:00", r#"{"onAir":false,"_index_":0}"#),
        ]
        .join("\n");
        let log = parse_log(&text, Seconds::from_integer(24)).unwrap();
        let spans = &log.sessions[0].dve_overlays;
        assert_eq!(spans.len(), 1, "{spans:?}");
        let span = &spans[0];
        assert_eq!(span.key, 0);
        assert_eq!(span.key_type, "DVE");
        assert_eq!(span.fill_source, 2);
        assert_eq!((span.start, span.end), (24, 96));
        assert_eq!(span.samples.len(), 3, "{:?}", span.samples);
        assert_eq!(
            span.samples[1],
            DveSample {
                frames: 48,
                transform: DveTransform {
                    x_size: 1.5,
                    y_size: 1.5,
                    x_pos: -1.0,
                    y_pos: 0.0,
                },
            }
        );
        assert_eq!(span.samples[2].frames, 72);
        assert_eq!(span.samples[2].transform.x_size, 1.6);
        assert_eq!(span.samples[2].transform.y_pos, 0.5);
    }

    #[test]
    fn a_fill_change_splits_an_on_air_span() {
        let text = [
            header(),
            update(
                "00:00:00:00",
                r#"{"keyType":"DVE","fillSource":1,"_index_":0}"#,
            ),
            update("00:00:01:00", r#"{"onAir":true,"_index_":0}"#),
            update("00:00:02:00", r#"{"fillSource":2,"_index_":0}"#),
            update("00:00:03:00", r#"{"onAir":false,"_index_":0}"#),
        ]
        .join("\n");
        let log = parse_log(&text, Seconds::from_integer(24)).unwrap();
        let spans = &log.sessions[0].dve_overlays;
        assert_eq!(spans.len(), 2, "{spans:?}");
        assert_eq!(
            (spans[0].fill_source, spans[0].start, spans[0].end),
            (1, 24, 48)
        );
        assert_eq!(
            (spans[1].fill_source, spans[1].start, spans[1].end),
            (2, 48, 72)
        );
    }

    #[test]
    fn same_frame_update_replaces_not_duplicates_sample() {
        let text = [
            header(),
            update(
                "00:00:00:12",
                r#"{"keyType":"DVE","fillSource":2,"_index_":0}"#,
            ),
            update("00:00:01:00", r#"{"onAir":true,"_index_":0}"#),
            update("00:00:01:00", r#"{"xPosPercent":-8.0,"_index_":0}"#),
            update("00:00:02:00", r#"{"onAir":false,"_index_":0}"#),
        ]
        .join("\n");
        let log = parse_log(&text, Seconds::from_integer(24)).unwrap();
        let span = &log.sessions[0].dve_overlays[0];
        assert_eq!(span.samples.len(), 1, "{:?}", span.samples);
        assert_eq!(span.samples[0].frames, 24);
        assert_eq!(span.samples[0].transform.x_pos, -8.0);
    }

    #[test]
    fn records_after_session_end_do_not_extend_overlays() {
        let text = [
            r#"{"version":1,"masterTimecode":"00:00:00:00","videoMode":"1080p24","mixEffectBlocks":[{"source":0,"onAir":true,"upstreamKeys":[{"keyType":"DVE","onAir":true,"fillSource":2,"_index_":0}]}],"sources":[{"_index_":0,"name":"Camera 1","file":"CAM 1 01.mp4","startTimecode":"00:00:00:00"}]}"#.into(),
            update("00:00:01:00", r#"{"onAir":false,"_index_":0}"#),
            r#"{"masterTimecode":"00:00:02:00","mixEffectBlocks":[{"source":0,"onAir":false,"upstreamKeys":[{"fillSource":1,"_index_":0}]}]}"#.into(),
        ]
        .join("\n");
        let log = parse_log(&text, Seconds::from_integer(24)).unwrap();
        let span = &log.sessions[0].dve_overlays[0];
        assert_eq!((span.start, span.end), (0, 24));
        assert!(!span.open_tail);
    }

    #[test]
    fn an_on_air_key_without_off_air_is_marked_open_tail() {
        let text = [
            r#"{"version":1,"masterTimecode":"00:00:00:00","videoMode":"1080p24","mixEffectBlocks":[{"source":0,"onAir":true,"upstreamKeys":[{"keyType":"DVE","onAir":false,"fillSource":2,"_index_":0}]}],"sources":[{"_index_":0,"name":"Camera 1","file":"CAM 1 01.mp4","startTimecode":"00:00:00:00"}]}"#.into(),
            update("00:00:01:00", r#"{"onAir":true,"_index_":0}"#),
        ]
        .join("\n");
        let log = parse_log(&text, Seconds::from_integer(24)).unwrap();
        let span = &log.sessions[0].dve_overlays[0];
        assert_eq!((span.start, span.end), (24, 24));
        assert!(span.open_tail);
    }
}
