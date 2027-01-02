//! `nile show`/`seek`: the project report, JSON view and playhead.

use super::*;
use nle_store::prelude::*;

fn secs_string(t: &Seconds) -> String {
    format!("{}/{}", t.numer(), t.denom())
}

fn map_spans_json(map: &TimeMap) -> Vec<serde_json::Value> {
    map.spans()
        .iter()
        .map(|span| {
            let (timeline_start, timeline_end) = span.timeline();
            let (source_start, source_end) = span.source();
            serde_json::json!({
                "timeline": [secs_string(&timeline_start), secs_string(&timeline_end)],
                "source": [secs_string(&source_start), secs_string(&source_end)],
            })
        })
        .collect()
}

fn show_json_with_maps(project: &Project) -> Result<serde_json::Value> {
    let mut value = serde_json::to_value(project)?;
    let mut maps = Vec::new();
    for (track_index, track) in project.timeline.tracks.iter().enumerate() {
        let assets: std::collections::BTreeSet<u32> = track
            .segments
            .iter()
            .filter_map(|segment| match segment {
                Segment::Clip(clip) => Some(clip.asset),
                _ => None,
            })
            .collect();
        for asset in assets {
            let map = TimeMap::from_track_for_asset(track, asset)?;
            if map.is_empty() {
                continue;
            }
            maps.push(serde_json::json!({
                "sequence": project.active_id(),
                "track_index": track_index,
                "asset": asset,
                "spans": map_spans_json(&map),
            }));
        }
    }
    value["time_maps"] = serde_json::Value::Array(maps);

    let mut group_maps = Vec::new();
    for group in &project.groups {
        for (track_index, track) in project.timeline.tracks.iter().enumerate() {
            let assets: std::collections::BTreeSet<u32> = track
                .segments
                .iter()
                .filter_map(|segment| match segment {
                    Segment::Clip(clip) => Some(clip.asset),
                    _ => None,
                })
                .collect();
            for asset in assets {
                let map =
                    project.group_time_map(project.active_id(), track_index, group.id, asset)?;
                if map.is_empty() {
                    continue;
                }
                group_maps.push(serde_json::json!({
                    "sequence": project.active_id(),
                    "track_index": track_index,
                    "group": group.id,
                    "asset": asset,
                    "spans": map_spans_json(&map),
                }));
            }
        }
    }
    value["group_maps"] = serde_json::Value::Array(group_maps);
    Ok(value)
}

pub(crate) fn cmd_show(
    project_path: &Path,
    json: bool,
    maps: bool,
    sequence: Option<u32>,
) -> Result<()> {
    let mut project = Project::load(project_path)?;
    if json {
        if sequence.is_some() {
            bail!("--json prints the whole project; omit --sequence");
        }
        let value = if maps {
            show_json_with_maps(&project)?
        } else {
            serde_json::to_value(&project)?
        };
        say!("{}", serde_json::to_string_pretty(&value)?);
        return Ok(());
    }
    if let Some(id) = sequence {
        project.select_sequence(id)?;
    }
    say!(
        "{} — {}",
        project_path.display(),
        show_report(&project).trim_end()
    );
    Ok(())
}

/// `nile seek [TIME]` — move the stored playhead (snapped to the frame grid,
/// clamped into the timeline) or print it. The TUI opens where it lands.
pub(crate) fn cmd_seek(project_path: &Path, at: Option<&str>) -> Result<()> {
    let mut guard = crate::session::WriteGuard::capture(project_path);
    let mut project = Project::load(project_path)?;
    let Some(s) = at else {
        say!("{}", format_seconds(&project.playhead));
        return Ok(());
    };
    let t = parse_signed_time(s).with_context(|| format!("invalid time {s:?}"))?;
    let landed = project.set_playhead(secs_f64(&t));
    let mut doc = Document::new(project);
    crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
    log::line(&format!("seek -> {landed} s"));
    let frame = frame_of(doc.fps.as_ref(), landed);
    match doc.fps {
        Some(_) => say!(
            "✓ playhead → {} s (f{frame})",
            format_seconds(&doc.playhead)
        ),
        None => say!("✓ playhead → {} s", format_seconds(&doc.playhead)),
    }
    Ok(())
}

pub(crate) fn show_report(project: &Project) -> String {
    let material = material_label(project);

    let mut out = String::new();
    if project.sequences.len() > 1 {
        out += &format!(
            "#{} {} · ",
            project.active_id(),
            project.active_sequence().name
        );
    }
    out += &format!("{material} · {} s", format_seconds(&project.timeline.end()));
    if let Some(fps) = &project.fps {
        out += &format!(" · {}/{} fps", fps.numer(), fps.denom());
    }
    if let Some(v) = &project.video {
        out += &format!(" · {}×{}", v.width, v.height);
    }
    if project.audio.is_active() {
        out += &format!(" · audio {}", project.audio.summary());
    }
    out += &format!(" · at {} s", format_seconds(&project.playhead));
    out.push('\n');

    for (ti, track) in project.timeline.tracks.iter().enumerate() {
        let mute = if track.muted { " (muted)" } else { "" };
        out += &format!("  {}{mute}\n", track_label(project, ti));

        let mut cursor = Seconds::from_integer(0);
        for (si, seg) in track.segments.iter().enumerate() {
            match seg {
                Segment::Transition(t) => {
                    let end = cursor + t.dur;
                    out += &transition_report(project, si, t, &cursor, &end);
                    cursor = end;
                }
                Segment::Text(t) => {
                    let end = cursor + t.duration;
                    out += &text_report(si, t, &cursor, &end);
                    cursor = end;
                }
                Segment::Gap(g) => {
                    let end = cursor + g.duration;
                    out += &format!(
                        "      [{si}] ┄ gap {}–{}\n",
                        format_seconds(&cursor),
                        format_seconds(&end)
                    );
                    cursor = end;
                }
                Segment::Adjustment(adjustment) => {
                    let end = cursor + adjustment.duration;
                    out += &adjustment_report(si, adjustment, &cursor, &end);
                    cursor = end;
                }
                Segment::Sequence(nested) => {
                    let end = cursor + nested.duration();
                    out += &nested_report(si, nested, &cursor, &end);
                    cursor = end;
                }
                Segment::Clip(clip) => {
                    let asset = project
                        .asset(clip.asset)
                        .map(|a| a.path.display().to_string())
                        .unwrap_or_else(|| "?".into());
                    let start = cursor;
                    let end = start + clip.duration();
                    let speed = if clip.speed != Seconds::from_integer(1) {
                        format!(" @{}×", format_seconds(&clip.speed))
                    } else {
                        String::new()
                    };
                    // A clip's effects apply in list order; static effects
                    // keep the compact kind list, while a keyed effect also
                    // shows its parameters and key count (`Effect::details`).
                    let fx = if clip.effects.is_empty() {
                        String::new()
                    } else {
                        let kinds: Vec<String> = clip
                            .effects
                            .iter()
                            .map(|e| {
                                if e.is_keyed() {
                                    format!("{} ({})", e.kind(), e.details())
                                } else {
                                    e.kind().to_string()
                                }
                            })
                            .collect();
                        format!("  · fx: {}", kinds.join(", "))
                    };
                    out += &format!(
                        "    [{si}] #{:<4}{:>9} – {:<9} {}{speed}  (src {}–{}){fx}\n",
                        clip.id,
                        format_seconds(&start),
                        format_seconds(&end),
                        asset,
                        format_seconds(&clip.asset_in),
                        format_seconds(&clip.asset_out)
                    );
                    cursor = end;
                }
            }
        }
    }
    if !project.groups.is_empty() {
        out += "  media groups\n";
        for group in &project.groups {
            out += &format!(
                "    group #{} {} · {} part(s)\n",
                group.id,
                group.name,
                group.parts.len()
            );
        }
    }
    out
}

/// One text segment's `show` line.
fn text_report(
    si: usize,
    t: &nle_core::timeline::TextSegment,
    start: &Seconds,
    end: &Seconds,
) -> String {
    format!(
        "      [{si}] text #{} \"{}\" {}–{} ({} bytes)\n",
        t.id,
        t.text.escape_debug(),
        format_seconds(start),
        format_seconds(end),
        t.text.len()
    )
}

/// One adjustment segment's `show` line: id, span, duration and effect list.
fn adjustment_report(
    si: usize,
    adjustment: &nle_core::timeline::AdjustmentSegment,
    start: &Seconds,
    end: &Seconds,
) -> String {
    let fx = if adjustment.effects.is_empty() {
        "fx: none".to_string()
    } else {
        let kinds: Vec<String> = adjustment
            .effects
            .iter()
            .map(|e| {
                if e.is_keyed() {
                    format!("{} ({})", e.kind(), e.details())
                } else {
                    e.kind().to_string()
                }
            })
            .collect();
        format!("fx: {}", kinds.join(", "))
    };
    format!(
        "      [{si}] ✦ adjustment #{} {}–{} (len {}) · {fx}\n",
        adjustment.id,
        format_seconds(start),
        format_seconds(end),
        format_seconds(&adjustment.duration)
    )
}

fn transition_report(
    project: &Project,
    si: usize,
    t: &nle_core::timeline::Transition,
    start: &Seconds,
    end: &Seconds,
) -> String {
    let frames = project
        .fps
        .map_or(0, |fps| (t.dur * fps).round().to_integer());
    format!(
        "      [{si}] ⟶ transition #{} {}–{} ({frames}f)\n",
        t.id,
        format_seconds(start),
        format_seconds(end)
    )
}

fn nested_report(
    si: usize,
    nested: &nle_core::timeline::NestedSequence,
    start: &Seconds,
    end: &Seconds,
) -> String {
    format!(
        "      [{si}] ⤢ nested sequence #{} {}–{} (seq #{} {}–{})\n",
        nested.id,
        format_seconds(start),
        format_seconds(end),
        nested.sequence,
        format_seconds(&nested.sequence_in),
        format_seconds(&nested.sequence_out)
    )
}

/// Direct nested spans on `sequence`: count and summed timeline duration.
/// Child material is not counted recursively, so summaries cannot double
/// count a child played twice.
pub(crate) fn nested_spans(sequence: &nle_core::Sequence) -> (usize, Seconds) {
    let mut count = 0usize;
    let mut total = Seconds::from_integer(0);
    for segment in sequence
        .timeline
        .tracks
        .iter()
        .flat_map(|track| track.segments.iter())
    {
        if let Segment::Sequence(nested) = segment {
            count += 1;
            total += nested.duration();
        }
    }
    (count, total)
}

/// Clips, texts, adjustment layers and nested spans across the active
/// timeline: "N clip(s)" plus any present counts.
fn material_label(project: &Project) -> String {
    let (mut clips, mut texts, mut adjustments) = (0usize, 0usize, 0usize);
    for segment in project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
    {
        match segment {
            Segment::Clip(_) => clips += 1,
            Segment::Text(_) => texts += 1,
            Segment::Adjustment(_) => adjustments += 1,
            _ => {}
        }
    }
    let mut label = format!("{clips} clip(s)");
    if texts > 0 {
        label += &format!(" + {texts} text");
    }
    if adjustments > 0 {
        label += &format!(" + {adjustments} adjustment");
    }
    let (nested, _) = nested_spans(project.active_sequence());
    if nested > 0 {
        label += &format!(" + {nested} nested");
    }
    label
}
