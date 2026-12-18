//! `--bake-effects`: render effect-bearing spans so Resolve sees their pixels.
//!
//! Standard OTIO has no transform/effect schema Resolve imports. We render
//! each contiguous span that carries clip effects through nile's own export
//! graph (the same slice/composite path as proxy renders), then put one opaque
//! baked clip per span on a top video track. The original cuts remain beneath
//! it and effects are cleared on the export clone so the ordinary OTIO lossy
//! policy does not also warn/drop them.

use std::path::Path;

use anyhow::{Context, Result, bail};

use nle_core::timeline::{Clip, Gap, Segment, Timeline, Track, TrackKind, TransitionSource};
use nle_core::{Project, Seconds};
use nle_ffmpeg::{AudioCodec, Encoder, ExportSpec, export_quiet, probe};

/// Build a temporary clone of `project` with every effect-bearing video span
/// rendered to media beside `output` and placed on a top video track. The
/// selected sequence is made active in the clone (the project is never saved).
pub(super) fn bake_effect_spans(
    project: &Project,
    sequence: u32,
    output: &Path,
) -> Result<Project> {
    if output == Path::new("-") {
        bail!("--bake-effects needs an output FILE (its rendered media lives beside it)");
    }
    let mut selected = project.clone();
    selected.select_sequence(sequence)?;
    let spans = effect_spans(&selected.timeline);
    if spans.is_empty() {
        return Ok(selected);
    }
    let target = super::follow_symlinks(output);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "timeline".into());
    let media_dir = parent.join(format!(".{stem}.otio-media"));
    std::fs::create_dir_all(&media_dir)
        .with_context(|| format!("creating {}", media_dir.display()))?;
    let media_dir = std::fs::canonicalize(&media_dir)?;
    let zero = Seconds::from_integer(0);
    let mut baked_assets = Vec::with_capacity(spans.len());
    for (index, (start, end)) in spans.iter().enumerate() {
        let timeline = Timeline {
            tracks: crate::proxy::slice_tracks(&selected, *start, *end),
        };
        let mut sub = selected.clone();
        sub.timeline = timeline;
        sub.playhead = zero;
        sub.audio = Default::default();
        let path = media_dir.join(format!("span-{index:03}.mp4"));
        let spec = ExportSpec {
            output: path.clone(),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "fast".into(),
            bitrate: "12M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            preview: false,
        };
        export_quiet(&sub, &spec)
            .with_context(|| format!("baking effect span #{index} ({start:?}..{end:?})"))?;
        let report = probe(&path).with_context(|| format!("probing {}", path.display()))?;
        let (asset, _) = selected.add_asset(path, report)?;
        baked_assets.push(asset);
    }

    // Effects are now pixels on the baked top track; clear them so the core
    // exporter does not report the same effects as lossy/dropped. Transitions
    // carry effects on their sides too.
    for track in &mut selected.timeline.tracks {
        for segment in &mut track.segments {
            match segment {
                Segment::Clip(clip) => clip.effects.clear(),
                Segment::Transition(transition) => {
                    for side in [&mut transition.a, &mut transition.b] {
                        if let TransitionSource::Clip { effects, .. } = side {
                            effects.clear();
                        }
                    }
                }
                Segment::Gap(_) | Segment::Text(_) => {}
            }
        }
    }

    let insert_at = selected
        .timeline
        .tracks
        .iter()
        .position(|track| track.kind != TrackKind::Video)
        .unwrap_or(selected.timeline.tracks.len());
    selected
        .timeline
        .tracks
        .insert(insert_at, Track::new(TrackKind::Video));
    let mut next_clip = Some(selected.next_clip_id()?);
    let mut cursor = zero;
    for ((start, end), asset) in spans.iter().zip(baked_assets) {
        if *start > cursor {
            selected.timeline.tracks[insert_at]
                .segments
                .push(Segment::Gap(Gap {
                    duration: *start - cursor,
                }));
        }
        let duration = *end - *start;
        let id = Project::take_clip_id(&mut next_clip)?;
        selected.timeline.tracks[insert_at]
            .segments
            .push(Segment::Clip(Clip::new(id, asset, zero, duration)));
        cursor = *end;
    }
    Ok(selected)
}

/// Contiguous timeline spans on video tracks whose clips/sides carry effects.
fn effect_spans(timeline: &Timeline) -> Vec<(Seconds, Seconds)> {
    let zero = Seconds::from_integer(0);
    let mut spans = Vec::new();
    for track in timeline.video_tracks() {
        let mut cursor = zero;
        for segment in &track.segments {
            let duration = segment.duration();
            let end = cursor + duration;
            let has_effect =
                match segment {
                    Segment::Clip(clip) => !clip.effects.is_empty(),
                    Segment::Transition(transition) => [&transition.a, &transition.b]
                        .into_iter()
                        .any(|side| match side {
                            TransitionSource::Clip { effects, .. } => !effects.is_empty(),
                            TransitionSource::Black => false,
                        }),
                    Segment::Gap(_) | Segment::Text(_) => false,
                };
            if has_effect && end > cursor {
                spans.push((cursor, end));
            }
            cursor = end;
        }
    }
    spans.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut merged: Vec<(Seconds, Seconds)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}
