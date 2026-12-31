//! Build nile overlay tracks from parsed ATEM upstream-key DVE spans.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use nle_core::atem::{DveOverlay, DveTransform, Log};
use nle_core::time::{checked_add, checked_sub, frames_to_seconds};
use nle_core::timeline::{
    Clip, Ease, Effect, Gap, OffsetKey, OffsetParams, ScaleKey, ScaleParams, Segment, Timeline,
    TrackKind,
};
use nle_core::{Project, Seconds};

use super::{probe_cached, resolve_source, seconds_between, take_clip};

/// ATEM's DVE position fields are in 1/32-frame units: `xPosPercent` 100 is
/// 3.125 frame widths. Calibrated against the Amaranth program recording.
const ATEM_DVE_POSITION_SCALE: f64 = 100.0 / 32.0;

type Span = (Seconds, Seconds, Clip);

#[allow(clippy::too_many_arguments)]
pub(super) fn add_overlay_tracks(
    project: &mut Project,
    timeline: &mut Timeline,
    next_clip: &mut u32,
    log: &Log,
    session_offsets: &[Seconds],
    show_dir: &Path,
    media: Option<&Path>,
    maps: &BTreeMap<String, PathBuf>,
    manifest: Option<&Value>,
    manifest_dir: Option<&Path>,
    fps: Seconds,
    canvas: (u32, u32),
    notes: &mut Vec<String>,
) -> Result<()> {
    let mut tracks: BTreeMap<u32, Vec<Span>> = BTreeMap::new();
    let mut warned_non_dve = std::collections::BTreeSet::new();
    for (si, session) in log.sessions.iter().enumerate() {
        let timeline_start = session_offsets.get(si).copied().unwrap_or_default();
        for overlay in &session.dve_overlays {
            if !overlay.key_type.eq_ignore_ascii_case("DVE") {
                if warned_non_dve.insert(overlay.key) {
                    notes.push(format!(
                        "warning: upstream key {} ({}) not imported (only DVE keys map to overlay clips)",
                        u64::from(overlay.key) + 1,
                        overlay.key_type
                    ));
                }
                continue;
            }
            let resolved = match resolve_source(
                log,
                session,
                overlay.fill_source,
                show_dir,
                media,
                maps,
                manifest,
                manifest_dir,
            ) {
                Ok(resolved) => resolved,
                Err(error) => {
                    notes.push(format!(
                        "warning: DVE key {} fill source {} skipped: {error}",
                        u64::from(overlay.key) + 1,
                        overlay.fill_source
                    ));
                    continue;
                }
            };
            let asset = probe_cached(project, &resolved.path)?;
            let start = seconds_between(session.start, overlay.start, fps)?;
            let mut end = seconds_between(session.start, overlay.end, fps)?;
            if overlay.open_tail && session.end.is_none() {
                let program_end = session_offsets
                    .get(si + 1)
                    .copied()
                    .unwrap_or_else(|| timeline.end());
                end = checked_sub(&program_end, &timeline_start)
                    .context("program end underflows in the switcher log")?;
            }
            if end <= start {
                continue;
            }
            let timeline_in = checked_add(&timeline_start, &start)
                .context("overlay start overflows in the switcher log")?;
            let timeline_out = checked_add(&timeline_start, &end)
                .context("overlay end overflows in the switcher log")?;
            let mut clip = Clip::new(take_clip(next_clip)?, asset, start, end);
            clip.effects = overlay_effects(overlay, fps, canvas)?;
            tracks
                .entry(overlay.key)
                .or_default()
                .push((timeline_in, timeline_out, clip));
        }
    }
    for (key, mut spans) in tracks {
        spans.sort_by_key(|span| span.0);
        let track = timeline.add_track(TrackKind::Video);
        let mut cursor = Seconds::from_integer(0);
        for (start, end, clip) in spans {
            if start < cursor {
                notes.push(format!(
                    "warning: overlapping DVE key {} spans skipped at {}",
                    u64::from(key) + 1,
                    nle_core::format_seconds(&start)
                ));
                continue;
            }
            if start > cursor {
                timeline.tracks[track].segments.push(Segment::Gap(Gap {
                    duration: checked_sub(&start, &cursor)
                        .context("gap span underflows in the switcher log")?,
                }));
            }
            cursor = end;
            timeline.tracks[track].segments.push(Segment::Clip(clip));
        }
    }
    Ok(())
}

/// Convert ATEM's scale/position samples into nile Offset+Scale effects.
///
/// nile's offset moves the picture relative to its current box and masks at
/// each step; offsetting before scaling with the pre-scaled offset
/// `2p / (1 + S)` produces the same affine map as ATEM's scale-about-centre
/// then translate, without clipping the zoomed picture at the edge.
fn overlay_effects(overlay: &DveOverlay, fps: Seconds, canvas: (u32, u32)) -> Result<Vec<Effect>> {
    let aspect = f64::from(canvas.0) / f64::from(canvas.1.max(1));
    let convert = |t: DveTransform| -> (ScaleParams, OffsetParams) {
        let (sx, sy) = (t.x_size, t.y_size);
        // ATEM y position is positive up; nile's offset y is positive down.
        let px = ATEM_DVE_POSITION_SCALE * t.x_pos / 100.0;
        let py = if t.y_pos == 0.0 {
            0.0
        } else {
            -ATEM_DVE_POSITION_SCALE * t.y_pos * aspect / 100.0
        };
        let offset = OffsetParams {
            x: 200.0 * px / (1.0 + sx),
            y: 200.0 * py / (1.0 + sy),
        };
        let scale = ScaleParams {
            w: sx * 100.0,
            h: sy * 100.0,
        };
        (scale, offset)
    };
    let Some(first) = overlay.samples.first() else {
        return Ok(Vec::new());
    };
    let (scale0, offset0) = convert(first.transform);
    let zero = Seconds::from_integer(0);
    let mut scale_keys = Vec::new();
    let mut offset_keys = Vec::new();
    let (mut prev_scale, mut prev_offset) = (scale0, offset0);
    let (mut last_scale_at, mut last_offset_at) = (zero, zero);
    let mut prev_frame = overlay.start;
    for sample in &overlay.samples[1..] {
        if sample.frames <= prev_frame {
            continue;
        }
        let step = frames_to_seconds(sample.frames - overlay.start, fps)
            .context("DVE keyframe time is too large to represent")?;
        let hold = frames_to_seconds(sample.frames - 1 - overlay.start, fps)
            .context("DVE keyframe time is too large to represent")?;
        // ATEM logs state changes at frame precision: hold the previous
        // transform until the frame before a change, then reach the new value
        // on the change frame (one frame of ramp only when changes are
        // adjacent). Each effect tracks its own last key, so a change to the
        // other effect does not shorten this effect's hold.
        let (scale, offset) = convert(sample.transform);
        if scale != prev_scale {
            if hold > last_scale_at {
                scale_keys.push(ScaleKey::new(hold, Ease::Linear, prev_scale));
            }
            scale_keys.push(ScaleKey::new(step, Ease::Linear, scale));
            last_scale_at = step;
            prev_scale = scale;
        }
        if offset != prev_offset {
            if hold > last_offset_at {
                offset_keys.push(OffsetKey::new(hold, Ease::Linear, prev_offset));
            }
            offset_keys.push(OffsetKey::new(step, Ease::Linear, offset));
            last_offset_at = step;
            prev_offset = offset;
        }
        prev_frame = sample.frames;
    }
    Ok(vec![
        Effect::Offset {
            x: offset0.x,
            y: offset0.y,
            keys: offset_keys,
            origin: zero,
        },
        Effect::Scale {
            w: scale0.w,
            h: scale0.h,
            keys: scale_keys,
            origin: zero,
        },
    ])
}

#[cfg(test)]
mod tests {
    use super::*;
    use nle_core::atem::DveSample;

    #[test]
    fn overlay_effects_convert_atem_size_and_signed_position() {
        let overlay = DveOverlay {
            key: 0,
            key_type: "DVE".into(),
            fill_source: 2,
            start: 0,
            end: 48,
            samples: vec![
                DveSample {
                    frames: 0,
                    transform: DveTransform {
                        x_size: 1.5,
                        y_size: 1.5,
                        x_pos: -2.4,
                        y_pos: 1.8,
                    },
                },
                DveSample {
                    frames: 24,
                    transform: DveTransform {
                        x_size: 1.5,
                        y_size: 1.5,
                        x_pos: 0.0,
                        y_pos: 0.0,
                    },
                },
            ],
            open_tail: false,
        };
        let effects = overlay_effects(&overlay, Seconds::from_integer(24), (1920, 1080)).unwrap();
        let [
            Effect::Offset { x, y, keys, .. },
            Effect::Scale { w, h, .. },
        ] = effects.as_slice()
        else {
            panic!("expected Offset then Scale");
        };
        assert_eq!((*w, *h), (150.0, 150.0));
        assert!((*x - -6.0).abs() < 1e-12, "x {x}");
        assert!((*y - -8.0).abs() < 1e-12, "y {y}");
        assert_eq!(keys.len(), 2, "hold at frame 23 then step at frame 24");
        assert_eq!(keys[0].at, Seconds::new(23, 24));
        assert_eq!((keys[0].x, keys[0].y), (-6.0, -8.0));
        assert_eq!(keys[1].at, Seconds::from_integer(1));
        assert_eq!((keys[1].x, keys[1].y), (0.0, 0.0));
        let zero = Seconds::from_integer(0);
        let offset = Effect::Offset {
            x: *x,
            y: *y,
            keys: keys.clone(),
            origin: zero,
        };
        let nle_core::timeline::ResolvedEffect::Offset(held) = offset.at(Seconds::new(1, 2)) else {
            panic!("offset");
        };
        assert_eq!((held.x, held.y), (-6.0, -8.0), "state holds between frames");
        let nle_core::timeline::ResolvedEffect::Offset(stepped) =
            offset.at(Seconds::from_integer(1))
        else {
            panic!("offset");
        };
        assert_eq!(
            (stepped.x, stepped.y),
            (0.0, 0.0),
            "state steps on frame 24"
        );
    }
    #[test]
    fn alternating_effect_changes_keep_each_effects_own_hold_key() {
        let overlay = DveOverlay {
            key: 0,
            key_type: "DVE".into(),
            fill_source: 2,
            start: 0,
            end: 30,
            samples: vec![
                DveSample {
                    frames: 0,
                    transform: DveTransform {
                        x_size: 1.0,
                        y_size: 1.0,
                        x_pos: 0.0,
                        y_pos: 0.0,
                    },
                },
                DveSample {
                    frames: 12,
                    transform: DveTransform {
                        x_size: 1.2,
                        y_size: 1.2,
                        x_pos: 0.0,
                        y_pos: 0.0,
                    },
                },
                DveSample {
                    frames: 23,
                    transform: DveTransform {
                        x_size: 1.2,
                        y_size: 1.2,
                        x_pos: -2.0,
                        y_pos: 0.0,
                    },
                },
                DveSample {
                    frames: 24,
                    transform: DveTransform {
                        x_size: 1.5,
                        y_size: 1.5,
                        x_pos: -2.0,
                        y_pos: 0.0,
                    },
                },
            ],
            open_tail: false,
        };
        let effects = overlay_effects(&overlay, Seconds::from_integer(30), (1920, 1080)).unwrap();
        let [
            Effect::Offset { keys: offset, .. },
            Effect::Scale { keys: scale, .. },
        ] = effects.as_slice()
        else {
            panic!("expected Offset then Scale");
        };
        let times = |keys: &[ScaleKey]| -> Vec<Seconds> { keys.iter().map(|key| key.at).collect() };
        assert_eq!(
            times(scale),
            vec![
                Seconds::new(11, 30),
                Seconds::new(12, 30),
                Seconds::new(23, 30),
                Seconds::new(24, 30)
            ],
            "an offset-only update does not shorten the scale hold"
        );
        let offset_times: Vec<Seconds> = offset.iter().map(|key| key.at).collect();
        assert_eq!(
            offset_times,
            vec![
                Seconds::new(22, 30),
                Seconds::new(23, 30),
                Seconds::new(24, 30)
            ],
            "position change holds, then scaling changes the pre-scaled mapping"
        );
    }
}
