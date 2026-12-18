//! Build nile overlay tracks from parsed ATEM upstream-key DVE spans.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde_json::Value;

use nle_core::atem::{DveOverlay, DveTransform, Log};
use nle_core::time::frames_to_seconds;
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
                        overlay.key + 1,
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
                        overlay.key + 1,
                        overlay.fill_source
                    ));
                    continue;
                }
            };
            let asset = probe_cached(project, &resolved.path)?;
            let mut end_frame = overlay.end;
            if overlay.open_tail && session.end.is_none() {
                let part_frames = nle_core::atem::manifest_part_frames(manifest, session.part, fps)
                    .or_else(|| {
                        project.asset(asset).and_then(|a| a.duration()).map(|d| {
                            (nle_core::secs_f64(&d) * nle_core::secs_f64(&fps)).round() as i64
                        })
                    });
                if let Some(tail) = part_frames
                    .filter(|frames| *frames > 0)
                    .and_then(|frames| session.start.checked_add(frames))
                {
                    end_frame = tail;
                }
            }
            let start = seconds_between(session.start, overlay.start, fps)?;
            let end = seconds_between(session.start, end_frame, fps)?;
            if end <= start {
                continue;
            }
            let timeline_in = timeline_start + start;
            let timeline_out = timeline_start + end;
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
                    key + 1,
                    nle_core::format_seconds(&start)
                ));
                continue;
            }
            if start > cursor {
                timeline.tracks[track].segments.push(Segment::Gap(Gap {
                    duration: start - cursor,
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
    let mut prev_frame = overlay.start;
    for sample in &overlay.samples[1..] {
        if sample.frames <= prev_frame {
            continue;
        }
        let gap = sample.frames - prev_frame;
        let step = frames_to_seconds(sample.frames - overlay.start, fps)
            .context("DVE keyframe time is too large to represent")?;
        // ATEM logs state changes at frame precision: hold the previous
        // transform until the frame before a change, then reach the new value
        // on the change frame (one frame of ramp only when changes are
        // adjacent). This avoids a long fake ramp across a held state.
        let hold = if gap > 1 {
            Some(
                frames_to_seconds(sample.frames - 1 - overlay.start, fps)
                    .context("DVE keyframe time is too large to represent")?,
            )
        } else {
            None
        };
        let (scale, offset) = convert(sample.transform);
        if scale != prev_scale {
            if let Some(hold) = hold {
                scale_keys.push(ScaleKey::new(hold, Ease::Linear, prev_scale));
            }
            scale_keys.push(ScaleKey::new(step, Ease::Linear, scale));
            prev_scale = scale;
        }
        if offset != prev_offset {
            if let Some(hold) = hold {
                offset_keys.push(OffsetKey::new(hold, Ease::Linear, prev_offset));
            }
            offset_keys.push(OffsetKey::new(step, Ease::Linear, offset));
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
}
