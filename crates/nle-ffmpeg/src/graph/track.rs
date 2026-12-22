//! The two graph emitters: the classic single-video concat and the
//! multi-track composite.
//!
//! One video track with no separate audio keeps the classic path
//! (byte-for-byte unchanged); anything else pads every track to the timeline
//! length, overlays video layers bottom→top and sums audio tracks with amix.
//! Upper-layer gaps are transparent (`black@0.0`, `yuva420p`) so lower layers
//! show through; the bottom layer's gaps are opaque black.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use nle_core::format_seconds;
use nle_core::timeline::{
    Effect, Segment, TextSegment, Track, TrackKind, Transition, TransitionKind, TransitionSource,
};
use nle_core::{Project, Seconds};

use super::CompileError;
use super::ExportPlan;
use super::adjustment::{
    composite_adjustment_track, composite_video_output, push_adjustment_layer,
    seed_adjustment_canvas,
};
use super::dip;
use super::effects::{clip_effects, effect_chain, effects_need_geometry};
use super::filter::{
    AUDIO_LAYOUT, AUDIO_RATE, audio_atempo, audio_post_chain, fit_chain, has_audio_material,
    secs_f64, video_setpts,
};
use super::stack::{StackArgs, has_keyed, keyed_stack_video};
use super::text::text_chain;

/// Distinct input files with the earliest source time each is used at.
///
/// A preview render seeks each input there (`-ss` + `-copyts`) instead of
/// decoding from 0: a 6 s window at 25 min into an 83 min source was ~50 s of
/// decode per window. Deliverables keep the old argv (see `run_export`), so
/// their bytes do not change.
struct Inputs {
    paths: Vec<PathBuf>,
    starts: Vec<Seconds>,
    /// Whether each input is a still image (the graph loops it).
    images: Vec<bool>,
    index_of: HashMap<u32, usize>,
}

impl Inputs {
    fn new() -> Self {
        Self {
            paths: Vec::new(),
            starts: Vec::new(),
            images: Vec::new(),
            index_of: HashMap::new(),
        }
    }

    fn index(&mut self, asset_id: u32, path: &Path, start: Seconds, image: bool) -> usize {
        if let Some(&i) = self.index_of.get(&asset_id) {
            if start < self.starts[i] {
                self.starts[i] = start;
            }
            self.images[i] |= image;
            return i;
        }
        let i = self.paths.len();
        self.paths.push(path.to_path_buf());
        self.starts.push(start);
        self.images.push(image);
        self.index_of.insert(asset_id, i);
        i
    }
}

/// One flattened segment for the filter graph.
enum Piece {
    Clip {
        input: usize,
        /// Source in-point (seconds into the file).
        src_start: String,
        /// Source span to trim (seconds of the file).
        src_dur: String,
        /// Timeline span the clip occupies (source / speed).
        out_dur: String,
        /// Exact clip duration.
        duration: Seconds,
        /// Playback rate; `1` is a no-op retime.
        speed: Seconds,
        /// Pre-rendered per-clip effect filters (empty when none).
        effects: String,
        /// Keyed effects render through the frame-pass stack compiler.
        keyed_effects: Option<Vec<Effect>>,
        canvas: Option<(u32, u32)>,
        has_audio: bool,
    },
    Gap {
        dur: String,
    },
}

/// The classic single-video-track graph: per-segment chains, one concat.
pub(super) fn compile_single_video(
    project: &Project,
    gain_db: Option<f64>,
    preview: bool,
    audio_only: bool,
) -> Result<ExportPlan, CompileError> {
    let track = project
        .timeline
        .video_track()
        .ok_or(CompileError::NoVideoTrack)?;
    if track.segments.is_empty() {
        return Err(CompileError::Empty);
    }
    let fps = project.fps.ok_or(CompileError::NoFps)?;
    let settings = project.video.as_ref().ok_or(CompileError::NoSize)?;
    let (w, h) = (settings.width, settings.height);
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());
    let scale = fit_chain(w, h, project.fit, false);

    let mut pieces: Vec<Piece> = Vec::new();
    let mut inputs = Inputs::new();

    for seg in &track.segments {
        match seg {
            Segment::Transition(_) => return Err(CompileError::Transition),
            Segment::Clip(c) => {
                pieces.push(single_clip_piece(
                    project,
                    c,
                    &mut inputs,
                    (w, h),
                    audio_only,
                )?);
            }
            Segment::Gap(g) => pieces.push(Piece::Gap {
                dur: format_seconds(&g.duration),
            }),
            Segment::Text(_) => return Err(CompileError::TextNeedsMultiTrack),
            Segment::Adjustment(_) => return Err(CompileError::AdjustmentNeedsMultiTrack),
        }
    }

    // Emit the graph.
    let duration = track.end();
    let audio_post = audio_post_chain(
        &project.audio,
        duration,
        has_audio_material(project, false),
        gain_db,
    );
    let mut graph = String::new();
    for (i, piece) in pieces.iter().enumerate() {
        match piece {
            Piece::Clip {
                input,
                src_start,
                src_dur,
                out_dur,
                duration,
                speed,
                effects,
                keyed_effects,
                canvas,
                has_audio,
            } => {
                if audio_only {
                    graph.push_str(&format!(
                        "color=c=black:s={w}x{h}:r={fps_s}:d={out_dur},format=yuv420p[v{i}];\n"
                    ));
                } else if let Some(keyed_fx) = keyed_effects {
                    graph.push_str(&keyed_stack_video(StackArgs {
                        input: *input,
                        src_start,
                        src_dur,
                        duration: *duration,
                        speed,
                        effects: keyed_fx,
                        canvas: canvas.unwrap_or((w, h)),
                        out: (w, h),
                        fit: project.fit,
                        transparent: false,
                        alpha: false,
                        preview,
                        fps_s: &fps_s,
                        fps,
                        label: &format!("v{i}"),
                    })?);
                } else {
                    graph.push_str(&format!(
                        "[{input}:v]trim=start={src_start}:duration={src_dur},{setpts},{effects}\
                         {scale},setsar=1,fps={fps_s},format=yuv420p[v{i}];\n",
                        setpts = video_setpts(speed),
                    ));
                }
                if *has_audio {
                    graph.push_str(&format!(
                        "[{input}:a]atrim=start={src_start}:duration={src_dur},asetpts=PTS-STARTPTS{atempo},\
                         aformat=sample_rates={rate}:channel_layouts={layout}[a{i}];\n",
                        atempo = audio_atempo(speed),
                        rate = AUDIO_RATE,
                        layout = AUDIO_LAYOUT
                    ));
                } else {
                    graph.push_str(&format!(
                        "anullsrc=r={rate}:cl={layout},atrim=duration={out_dur},\
                         asetpts=PTS-STARTPTS[a{i}];\n",
                        rate = AUDIO_RATE,
                        layout = AUDIO_LAYOUT
                    ));
                }
            }
            Piece::Gap { dur } => {
                graph.push_str(&format!(
                    "color=c=black:s={w}x{h}:r={fps_s}:d={dur},format=yuv420p[v{i}];\n"
                ));
                graph.push_str(&format!(
                    "anullsrc=r={rate}:cl={layout},atrim=duration={dur},\
                     asetpts=PTS-STARTPTS[a{i}];\n",
                    rate = AUDIO_RATE,
                    layout = AUDIO_LAYOUT
                ));
            }
        }
    }
    let n = pieces.len();
    let v_in: String = (0..n).map(|i| format!("[v{i}]")).collect();
    let a_in: String = (0..n).map(|i| format!("[a{i}]")).collect();
    graph.push_str(&format!("{v_in}concat=n={n}:v=1:a=0[vout];\n"));
    graph.push_str(&format!("{a_in}concat=n={n}:v=0:a=1{audio_post}[aout]\n"));

    let frames = (secs_f64(&duration) * secs_f64(&fps)).round() as i64;
    Ok(ExportPlan {
        inputs: inputs.paths,
        input_starts: inputs.starts,
        input_images: inputs.images,
        graph,
        width: w,
        height: h,
        fps,
        frames,
        duration,
        texts: Vec::new(),
    })
}

/// One clip's classic-path piece: its input slot, source/duration strings and
/// pre-rendered effects (empty under `audio_only` or a keyed crop).
fn single_clip_piece(
    project: &Project,
    c: &nle_core::Clip,
    inputs: &mut Inputs,
    size: (u32, u32),
    audio_only: bool,
) -> Result<Piece, CompileError> {
    let asset = project
        .asset(c.asset)
        .ok_or(CompileError::MissingAsset(c.asset))?;
    // One -i per distinct asset; the graph is sequential, so inputs are never
    // busy twice.
    let input = inputs.index(c.asset, &asset.path, c.asset_in, asset.is_image());
    let keyed_effects = (!audio_only && has_keyed(&c.effects)).then(|| c.effects.clone());
    if keyed_effects.is_some() && effects_need_geometry(&c.effects) && asset.video_size().is_none()
    {
        return Err(CompileError::MissingGeometry(c.asset));
    }
    Ok(Piece::Clip {
        input,
        src_start: format_seconds(&c.asset_in),
        src_dur: format_seconds(&c.source_duration()),
        out_dur: format_seconds(&c.duration()),
        duration: c.duration(),
        speed: c.speed,
        effects: if audio_only || keyed_effects.is_some() {
            String::new()
        } else {
            clip_effects(c, asset, size)?
        },
        keyed_effects,
        canvas: asset.video_size(),
        has_audio: asset.probe.has_audio(),
    })
}

/// One clip side's rendered source duration and speed, refusing a side whose
/// span or `span / dur` rate does not fit the exact rational.
fn transition_side_source(
    side: &TransitionSource,
    dur: Seconds,
    id: u32,
) -> Result<(String, Seconds), CompileError> {
    let span = side
        .checked_span()
        .ok_or(CompileError::TransitionRate(id))?;
    let speed = side
        .checked_rate(dur)
        .ok_or(CompileError::TransitionRate(id))?;
    Ok((format_seconds(&span), speed))
}

/// Multi-track graph: each video track is a layer composited bottom→top
/// with `overlay` — gaps in an upper layer are transparent (`black@0.0`,
/// `yuva420p`) so lower layers show through; the bottom layer's gaps are
/// opaque black. Every track's audio is summed with `amix`. Each layer is
/// padded to the timeline length so overlay/amix span the whole timeline
/// regardless of individual track lengths.
pub(super) fn compile_multi_track(
    project: &Project,
    gain_db: Option<f64>,
    preview: bool,
    audio_only: bool,
) -> Result<ExportPlan, CompileError> {
    let fps = project.fps.ok_or(CompileError::NoFps)?;
    let settings = project.video.as_ref().ok_or(CompileError::NoSize)?;
    let (w, h) = (settings.width, settings.height);
    let fps_s = format!("{}/{}", fps.numer(), fps.denom());
    let geo = Geometry {
        w,
        h,
        fps_s: &fps_s,
    };
    let total = project.timeline.end();
    if total <= Seconds::from_integer(0) {
        return Err(CompileError::Empty);
    }
    if project.timeline.video_tracks().next().is_none() {
        return Err(CompileError::NoVideoTrack);
    }

    let tracks_only = project.audio_source == nle_core::AudioSource::Tracks;
    let audio_post = multi_audio_post(project, total, tracks_only, gain_db);
    let mut graph = String::new();
    let mut inputs = Inputs::new();
    let mut texts: Vec<super::TextPayload> = Vec::new();

    let (included, base_video) = included_tracks(project);
    let adjustment_mode = super::has_adjustment(project);
    let mut video_labels: Vec<String> = Vec::new();
    let mut audio_labels: Vec<String> = Vec::new();
    let mut adjustment_composite =
        adjustment_mode.then(|| seed_adjustment_canvas(&mut graph, (w, h), &fps_s, total));

    // A fully muted picture is still a black canvas; inject one so the audio
    // tracks have a layer to sit under (the proxy graph does the same).
    if !adjustment_mode
        && included
            .iter()
            .all(|&ti| project.timeline.tracks[ti].kind != TrackKind::Video)
    {
        push_black_canvas(&mut graph, &mut video_labels, (w, h), &fps_s, total);
    }

    for &ti in &included {
        let track = &project.timeline.tracks[ti];
        let is_video = track.kind == TrackKind::Video;
        // Upper video layers are transparent where they have no clip.
        let transparent = is_video && Some(ti) != base_video;
        let scale = fit_chain(w, h, project.fit, transparent);
        let mut v_labels: Vec<String> = Vec::new();
        let mut a_labels: Vec<String> = Vec::new();
        let mut idx = 0usize;

        for seg in &track.segments {
            match seg {
                // A transition: two source sides, each retimed to exactly
                // `dur`, crossfaded into one video output and one audio.
                // Video-only: the edit paths refuse one on an audio track
                // (`TransitionsNeedVideo`), and a hand-edited project that
                // holds one must not compile into a graph whose xfade
                // reads a stream that isn't there.
                Segment::Transition(tr) => {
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
                                let input =
                                    inputs.index(*asset_id, &asset.path, *src_in, asset.is_image());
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
                                    let fx = effect_chain(effects, asset, (w, h))?;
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
                        vl.push(v);
                        al.push(a);
                    }
                    if alpha.is_some() {
                        // One side with an alpha fade, composited over the
                        // lower track: no black source and no xfade.
                        v_labels.push(format!("[{}]", vl[0]));
                        a_labels.push(format!("[{}]", al[0]));
                    } else {
                        emit_transition_video(&mut graph, tr, (&vl[0], &vl[1]), fps, (ti, idx))?;
                        graph.push_str(&format!(
                            "[{}][{}]acrossfade=d={dur_s}[a{ti}_{idx}];\n",
                            al[0], al[1]
                        ));
                        v_labels.push(format!("[v{ti}_{idx}]"));
                        a_labels.push(format!("[a{ti}_{idx}]"));
                    }
                }
                Segment::Clip(c) => {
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
                                fps_s: &fps_s,
                                fps,
                                label: &format!("v{ti}_{idx}"),
                            })?);
                        } else {
                            graph.push_str(&format!(
                                "[{input}:v]trim=start={src_start}:duration={src_dur},{setpts},{effects}\
                                 {scale},setsar=1,fps={fps_s},format=yuva420p[v{ti}_{idx}];\n",
                                setpts = video_setpts(&c.speed),
                                effects = clip_effects(c, asset, (w, h))?,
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
                        push_audio_silence(&mut graph, &mut a_labels, &out_dur, ti, idx);
                    }
                }
                Segment::Gap(g) => {
                    let dur = format_seconds(&g.duration);
                    if is_video {
                        push_video_gap(&mut graph, &mut v_labels, &geo, transparent, &dur, ti, idx);
                    }
                    push_audio_silence(&mut graph, &mut a_labels, &dur, ti, idx);
                }
                Segment::Text(t) => {
                    let emit = TextEmit {
                        graph: &mut graph,
                        video_labels: &mut v_labels,
                        audio_labels: &mut a_labels,
                        texts: &mut texts,
                        geo: &geo,
                    };
                    push_text_layer(emit, t, is_video, transparent, audio_only, ti, idx)?;
                }
                Segment::Adjustment(a) => push_adjustment_layer(
                    &mut graph,
                    &mut v_labels,
                    &mut a_labels,
                    &geo,
                    a,
                    is_video,
                    ti,
                    idx,
                )?,
            }
            idx += 1;
        }

        finish_layer(
            &mut LayerOut {
                graph: &mut graph,
                video_labels: &mut video_labels,
                audio_labels: &mut audio_labels,
            },
            (track, &geo),
            (&mut v_labels, &mut a_labels),
            (ti, idx),
            (is_video, transparent),
            total,
        );
        if adjustment_mode && is_video {
            composite_adjustment_track(
                &mut graph,
                &mut video_labels,
                &mut adjustment_composite,
                track,
                &geo,
                total,
                fps,
                audio_only,
                ti,
            )?;
        }
    }

    // Video: overlay bottom→top (all layers are yuva420p), then drop alpha.
    let vcomp = composite_video_output(
        &mut graph,
        adjustment_mode,
        adjustment_composite,
        &video_labels,
    )?;
    graph.push_str(&format!("{vcomp}format=yuv420p[vout];\n"));

    finish_audio(&mut graph, &audio_labels, &audio_post);

    let frames = (secs_f64(&total) * secs_f64(&fps)).round() as i64;
    Ok(ExportPlan {
        inputs: inputs.paths,
        input_starts: inputs.starts,
        input_images: inputs.images,
        graph,
        width: w,
        height: h,
        fps,
        frames,
        duration: total,
        texts,
    })
}

/// The videos and lowest video track that contribute layers.
fn included_tracks(project: &Project) -> (Vec<usize>, Option<usize>) {
    let included: Vec<usize> = project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| !t.muted && (t.kind == TrackKind::Video || !t.segments.is_empty()))
        .map(|(i, _)| i)
        .collect();
    let base_video = included
        .iter()
        .copied()
        .find(|&i| project.timeline.tracks[i].kind == TrackKind::Video);
    (included, base_video)
}

/// Sum the track audio layers into `[aout]` with the programme audio post.
fn finish_audio(graph: &mut String, audio_labels: &[String], audio_post: &str) {
    if audio_labels.len() == 1 {
        graph.push_str(&format!("{}anull{audio_post}[aout]\n", audio_labels[0]));
    } else {
        let ins: String = audio_labels.concat();
        let n = audio_labels.len();
        graph.push_str(&format!(
            "{ins}amix=inputs={n}:normalize=0{audio_post}[aout]\n"
        ));
    }
}

/// The multi-track programme audio-post filters for the whole timeline.
fn multi_audio_post(
    project: &Project,
    total: Seconds,
    tracks_only: bool,
    gain_db: Option<f64>,
) -> String {
    audio_post_chain(
        &project.audio,
        total,
        has_audio_material(project, tracks_only),
        gain_db,
    )
}

/// Join the two rendered transition sides: `xfade` for dissolve/fadeblack,
/// the two frame-exact color halves for a dip.
fn emit_transition_video(
    graph: &mut String,
    tr: &Transition,
    (a, b): (&str, &str),
    fps: Seconds,
    (ti, idx): (usize, usize),
) -> Result<(), CompileError> {
    match tr.kind {
        TransitionKind::Dissolve | TransitionKind::FadeBlack => {
            let xfade = if tr.kind == TransitionKind::Dissolve {
                "fade"
            } else {
                "fadeblack"
            };
            let dur_s = format_seconds(&tr.dur);
            graph.push_str(&format!(
                "[{a}][{b}]xfade=transition={xfade}:duration={dur_s}:offset=0,\
                 format=yuva420p[v{ti}_{idx}];\n"
            ));
        }
        TransitionKind::Dip { color } => {
            dip::emit(graph, (a, b), (tr.dur, fps), color, tr.id, ti, idx)?;
        }
    }
    Ok(())
}

/// What a finished layer appends to (the graph and the outer label lists).
struct LayerOut<'a> {
    graph: &'a mut String,
    video_labels: &'a mut Vec<String>,
    audio_labels: &'a mut Vec<String>,
}

/// Pad a track's layer to the timeline length, concatenate its segments and
/// push the track's output labels.
#[allow(clippy::type_complexity)]
fn finish_layer(
    out: &mut LayerOut<'_>,
    (track, geo): (&Track, &Geometry<'_>),
    (v_labels, a_labels): (&mut Vec<String>, &mut Vec<String>),
    (ti, mut idx): (usize, usize),
    (is_video, transparent): (bool, bool),
    total: Seconds,
) {
    if track.end() < total {
        let dur = format_seconds(&(total - track.end()));
        if is_video {
            push_video_gap(out.graph, v_labels, geo, transparent, &dur, ti, idx);
        }
        push_audio_silence(out.graph, a_labels, &dur, ti, idx);
        idx += 1;
    }
    let n = idx;
    let v_in: String = v_labels.concat();
    let a_in: String = a_labels.concat();
    if is_video {
        out.graph
            .push_str(&format!("{v_in}concat=n={n}:v=1:a=0[vt{ti}];\n"));
        out.video_labels.push(format!("[vt{ti}]"));
    }
    out.graph
        .push_str(&format!("{a_in}concat=n={n}:v=0:a=1[at{ti}];\n"));
    out.audio_labels.push(format!("[at{ti}]"));
}

/// The shared state a text layer emits into (one struct keeps the
/// multi-track loop within its measured size).
struct TextEmit<'a> {
    graph: &'a mut String,
    video_labels: &'a mut Vec<String>,
    audio_labels: &'a mut Vec<String>,
    texts: &'a mut Vec<super::TextPayload>,
    geo: &'a Geometry<'a>,
}

/// Emit one text segment: the drawtext video chain (or a transparent/base gap
/// stand-in under `audio_only`) plus silence audio, pushing both labels.
fn push_text_layer(
    emit: TextEmit<'_>,
    t: &TextSegment,
    is_video: bool,
    transparent: bool,
    audio_only: bool,
    ti: usize,
    idx: usize,
) -> Result<(), CompileError> {
    if !is_video {
        return Err(CompileError::TextOnAudioTrack);
    }
    let dur = format_seconds(&t.duration);
    if audio_only {
        push_video_gap(
            emit.graph,
            emit.video_labels,
            emit.geo,
            transparent,
            &dur,
            ti,
            idx,
        );
    } else {
        let label = format!("v{ti}_{idx}");
        let chain = text_chain(
            t,
            emit.geo.w,
            emit.geo.h,
            emit.geo.fps_s,
            &dur,
            emit.texts,
            &label,
        )?;
        emit.graph.push_str(&chain);
        emit.video_labels.push(format!("[{label}]"));
    }
    push_audio_silence(emit.graph, emit.audio_labels, &dur, ti, idx);
    Ok(())
}

/// Whether any lower, unmuted video track has picture (a clip or a blend)
/// anywhere in `[start, end)`. A gap is transparent there, so a black side
/// still means black.
fn lower_has_picture(project: &Project, ti: usize, start: Seconds, end: Seconds) -> bool {
    project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .filter(|(index, track)| *index < ti && track.kind == TrackKind::Video && !track.muted)
        .any(|(_, track)| {
            let mut at = Seconds::from_integer(0);
            for segment in &track.segments {
                let next = at + segment.duration();
                if next > start && at < end && !matches!(segment, Segment::Gap(_)) {
                    return true;
                }
                at = next;
            }
            false
        })
}

/// Output geometry shared by the multi-track emit helpers.
pub(super) struct Geometry<'a> {
    pub(super) w: u32,
    pub(super) h: u32,
    pub(super) fps_s: &'a str,
}

/// A gap on a video layer: opaque black (base) or fully transparent (upper).
pub(super) fn push_video_gap(
    graph: &mut String,
    labels: &mut Vec<String>,
    geo: &Geometry,
    transparent: bool,
    dur: &str,
    ti: usize,
    idx: usize,
) {
    let color = if transparent { "black@0.0" } else { "black" };
    graph.push_str(&format!(
        "color=c={color}:s={w}x{h}:r={fps}:d={dur},format=yuva420p[v{ti}_{idx}];\n",
        w = geo.w,
        h = geo.h,
        fps = geo.fps_s
    ));
    labels.push(format!("[v{ti}_{idx}]"));
}

/// A black base layer for a fully muted picture, so the audio tracks still
/// have a video layer to sit under.
fn push_black_canvas(
    graph: &mut String,
    video_labels: &mut Vec<String>,
    (w, h): (u32, u32),
    fps_s: &str,
    total: Seconds,
) {
    graph.push_str(&format!(
        "color=c=black:s={w}x{h}:r={fps_s}:d={dur},format=yuva420p[vbase];\n",
        dur = format_seconds(&total)
    ));
    video_labels.push("[vbase]".into());
}

/// A silence segment for a track's audio. Pushes its output label too.
pub(super) fn push_audio_silence(
    graph: &mut String,
    labels: &mut Vec<String>,
    dur: &str,
    ti: usize,
    idx: usize,
) {
    graph.push_str(&format!(
        "anullsrc=r={rate}:cl={layout},atrim=duration={dur},\
         asetpts=PTS-STARTPTS[a{ti}_{idx}];\n",
        rate = AUDIO_RATE,
        layout = AUDIO_LAYOUT
    ));
    labels.push(format!("[a{ti}_{idx}]"));
}
