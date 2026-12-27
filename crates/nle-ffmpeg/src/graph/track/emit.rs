//! Segment emitters split out of the multi-track graph compiler.

use super::*;

/// Emit one transition segment (video sides + crossfade/alpha fade) into the
/// current layer.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_transition_segment(
    project: &Project,
    graph: &mut String,
    inputs: &mut Inputs,
    labels: (&mut Vec<String>, &mut Vec<String>),
    tr: &Transition,
    ti: usize,
    idx: usize,
    track: &Track,
    is_video: bool,
    base_video: Option<usize>,
    w: u32,
    h: u32,
    fps_s: &str,
    fps: Seconds,
    scale: &str,
    audio_only: bool,
    tracks_only: bool,
) -> Result<(), CompileError> {
    let (v_labels, a_labels) = labels;
    if !is_video {
        return Err(CompileError::TransitionOnAudioTrack);
    }
    let dur = tr.dur;
    let dur_s = format_seconds(&dur);
    // A black side on an upper layer is the usual
    // clip-at-the-edge blend. When a lower layer carries
    // picture across the span, the blend is between that
    // upper segment and the lower composite: a black side
    // would paint over it. Fade the surviving side's alpha
    // instead, so the overlay reveals the lower layer.
    let a_black = matches!(tr.a, TransitionSource::Black);
    let b_black = matches!(tr.b, TransitionSource::Black);
    let start = track.start_of(idx);
    let alpha = if is_video
        && Some(ti) != base_video
        && (a_black ^ b_black)
        && !matches!(tr.kind, TransitionKind::Dip { .. })
        && lower_has_picture(project, ti, start, start + dur)
    {
        Some(if a_black {
            (&tr.b, true)
        } else {
            (&tr.a, false)
        })
    } else {
        None
    };
    let sides: Vec<(&TransitionSource, &str, Option<bool>)> = match alpha {
        Some((side, fade_in)) => vec![(side, "x", Some(fade_in))],
        None => vec![(&tr.a, "a", None), (&tr.b, "b", None)],
    };
    let (mut vl, mut al) = (Vec::new(), Vec::new());
    for (side, tag, fade_in) in sides {
        let (v, a) = emit_transition_side(
            project,
            graph,
            inputs,
            side,
            tr,
            tag,
            fade_in,
            dur,
            &dur_s,
            ti,
            idx,
            w,
            h,
            fps_s,
            scale,
            is_video,
            audio_only,
            tracks_only,
        )?;
        vl.push(v);
        al.push(a);
    }
    if alpha.is_some() {
        // One side with an alpha fade, composited over the
        // lower track: no black source and no xfade.
        v_labels.push(format!("[{}]", vl[0]));
        a_labels.push(format!("[{}]", al[0]));
    } else {
        emit_transition_video(graph, tr, (&vl[0], &vl[1]), fps, (ti, idx))?;
        graph.push_str(&format!(
            "[{}][{}]acrossfade=d={dur_s}[a{ti}_{idx}];\n",
            al[0], al[1]
        ));
        v_labels.push(format!("[v{ti}_{idx}]"));
        a_labels.push(format!("[a{ti}_{idx}]"));
    }

    Ok(())
}

/// Emit one transition side (video and audio branches) and return its labels.
#[allow(clippy::too_many_arguments)]
fn emit_transition_side(
    project: &Project,
    graph: &mut String,
    inputs: &mut Inputs,
    side: &TransitionSource,
    tr: &Transition,
    tag: &str,
    fade_in: Option<bool>,
    dur: Seconds,
    dur_s: &str,
    ti: usize,
    idx: usize,
    w: u32,
    h: u32,
    fps_s: &str,
    scale: &str,
    is_video: bool,
    audio_only: bool,
    tracks_only: bool,
) -> Result<(String, String), CompileError> {
    let v = format!("t{ti}_{idx}_v{tag}");
    let a = format!("t{ti}_{idx}_a{tag}");
    let fade = fade_in.map(|fade_in| {
        let direction = if fade_in { "in" } else { "out" };
        (
            format!(",fade=t={direction}:st=0:d={dur_s}:alpha=1"),
            format!(",afade=t={direction}:st=0:d={dur_s}"),
        )
    });
    match side {
        TransitionSource::Black => {
            graph.push_str(&format!(
                "color=c=black:s={w}x{h}:r={fps_s}:d={dur_s},\
                                     format=yuva420p[{v}];\n"
            ));
            graph.push_str(&format!(
                "anullsrc=r={rate}:cl={layout},atrim=duration={dur_s},\
                                     asetpts=PTS-STARTPTS[{a}];\n",
                rate = AUDIO_RATE,
                layout = AUDIO_LAYOUT
            ));
        }
        TransitionSource::Clip {
            asset: asset_id,
            src_in,
            effects,
            ..
        } => {
            let asset = project
                .asset(*asset_id)
                .ok_or(CompileError::MissingAsset(*asset_id))?;
            let input = inputs.index(*asset_id, &asset.path, *src_in, asset.is_image());
            let src_start = format_seconds(src_in);
            // The span renders into `dur`, so its rate is
            // source-per-timeline = src_dur / dur.
            let (src_dur, speed) = transition_side_source(side, dur, tr.id)?;
            let (vfade, afade) = fade
                .as_ref()
                .map(|(video, audio)| (video.as_str(), audio.as_str()))
                .unwrap_or(("", ""));
            if audio_only {
                graph.push_str(&format!(
                    "color=c=black:s={w}x{h}:r={fps_s}:d={dur_s},\
                                         format=yuva420p[{v}];\n"
                ));
            } else {
                // The side is the neighbour's material, so its
                // effects apply here too (the monitor proxy and
                // the export use this same chain).
                let fx = effect_chain(effects, asset, (w, h), &v)?;
                graph.push_str(&format!(
                    "[{input}:v]trim=start={src_start}:duration={src_dur},\
                                         {setpts},{fx}{scale},setsar=1,fps={fps_s},\
                                         format=yuva420p{vfade}[{v}];\n",
                    setpts = video_setpts(&speed)
                ));
            }
            if asset.probe.has_audio() && (!tracks_only || !is_video) {
                graph.push_str(&format!(
                                        "[{input}:a]atrim=start={src_start}:duration={src_dur},\
                                         asetpts=PTS-STARTPTS{atempo}{afade},aformat=sample_rates={rate}:\
                                         channel_layouts={layout}[{a}];\n",
                                        atempo = audio_atempo(&speed),
                                        rate = AUDIO_RATE,
                                        layout = AUDIO_LAYOUT
                                    ));
            } else {
                graph.push_str(&format!(
                    "anullsrc=r={rate}:cl={layout},atrim=duration={dur_s},\
                                         asetpts=PTS-STARTPTS[{a}];\n",
                    rate = AUDIO_RATE,
                    layout = AUDIO_LAYOUT
                ));
            }
        }
    }
    Ok((v, a))
}

/// Emit one clip segment (video effect chain/keyed stack + audio branch).
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_clip_segment(
    project: &Project,
    graph: &mut String,
    inputs: &mut Inputs,
    labels: (&mut Vec<String>, &mut Vec<String>),
    c: &nle_core::timeline::Clip,
    ti: usize,
    idx: usize,
    is_video: bool,
    w: u32,
    h: u32,
    fps_s: &str,
    fps: Seconds,
    scale: &str,
    transparent: bool,
    audio_only: bool,
    tracks_only: bool,
    preview: bool,
) -> Result<(), CompileError> {
    let (v_labels, a_labels) = labels;
    let asset = project
        .asset(c.asset)
        .ok_or(CompileError::MissingAsset(c.asset))?;
    let input = inputs.index(c.asset, &asset.path, c.asset_in, asset.is_image());
    let src_start = format_seconds(&c.asset_in);
    let src_dur = format_seconds(&c.source_duration());
    let out_dur = format_seconds(&c.duration());
    if is_video {
        if audio_only {
            graph.push_str(&format!(
                "color=c=black:s={w}x{h}:r={fps_s}:d={out_dur},\
                                 format=yuva420p[v{ti}_{idx}];\n"
            ));
        } else if has_keyed(&c.effects) {
            // Match the single-track path: the stack runs on
            // the asset's own picture box so the sequence fit
            // letterboxes/crops from the source aspect, not an
            // already-output-sized canvas.
            let canvas = if effects_need_geometry(&c.effects) {
                asset
                    .video_size()
                    .ok_or(CompileError::MissingGeometry(c.asset))?
            } else {
                asset.video_size().unwrap_or((w, h))
            };
            graph.push_str(&keyed_stack_video(StackArgs {
                input,
                src_start: &src_start,
                src_dur: &src_dur,
                duration: c.duration(),
                speed: &c.speed,
                effects: &c.effects,
                canvas,
                out: (w, h),
                fit: project.fit,
                transparent,
                alpha: true,
                preview,
                fps_s,
                fps,
                label: &format!("v{ti}_{idx}"),
            })?);
        } else {
            graph.push_str(&format!(
                "[{input}:v]trim=start={src_start}:duration={src_dur},{setpts},{effects}\
                                 {scale},setsar=1,fps={fps_s},format=yuva420p[v{ti}_{idx}];\n",
                setpts = video_setpts(&c.speed),
                effects = clip_effects(c, asset, (w, h), &format!("v{ti}_{idx}"))?,
            ));
        }
        v_labels.push(format!("[v{ti}_{idx}]"));
    }
    if asset.probe.has_audio() && (!tracks_only || !is_video) {
        graph.push_str(&format!(
            "[{input}:a]atrim=start={src_start}:duration={src_dur},asetpts=PTS-STARTPTS{atempo},\
                             aformat=sample_rates={rate}:channel_layouts={layout}[a{ti}_{idx}];\n",
            atempo = audio_atempo(&c.speed),
            rate = AUDIO_RATE,
            layout = AUDIO_LAYOUT
        ));
        a_labels.push(format!("[a{ti}_{idx}]"));
    } else {
        push_audio_silence(graph, a_labels, &out_dur, ti, idx);
    }

    Ok(())
}
