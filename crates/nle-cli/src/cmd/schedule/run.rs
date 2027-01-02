//! The chunk scheduler: render every chunk, fall back to CPU, and mux.

use super::*;

use super::cache::chunk_hash;
use super::planner::{Chunk, boundaries_on_frames, choose_cuts, chunks, fmt, frame_aligned};

pub(crate) fn run(
    project: &Project,
    project_path: &Path,
    output: &Path,
    options: &ExportOptions,
    workers: usize,
    quiet: bool,
    skipped: &mut Option<&'static str>,
) -> Result<Option<String>> {
    let total = project.timeline.end();
    if total <= Seconds::from_integer(0) || workers < 2 {
        *skipped = Some("nothing to split");
        return Ok(None);
    }
    // Nested windows are only expanded by the export graph compiler; the
    // chunk planner and chunk cache key do not inspect child content yet, so
    // keep nested exports single-pass until slice 3 owns cache invalidation.
    if project.timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Sequence(_)))
    }) {
        *skipped = Some("nested sequences render in one pass");
        return Ok(None);
    }
    // The serial graph rounds sub-frame segment spans to frames. Chunk trims
    // use exact wall-clock windows, so a sub-frame segment (or a source cut
    // between source frames) can make the two paths differ by a frame at a
    // boundary. Only chunk when both the timeline and the source cuts land on
    // their frame grids.
    if !frame_aligned(project) {
        log::line("chunked export needs frame-aligned segments; using one encoder");
        *skipped = Some("chunks need frame-aligned cuts");
        return Ok(None);
    }
    // The planner is all-or-nothing: if any candidate (a transition midpoint
    // included) cannot land on the frame grid, no chunk is trustworthy.
    let Some(cuts) = choose_cuts(project, workers) else {
        log::line("chunked export needs frame-aligned cuts; using one encoder");
        *skipped = Some("chunks need frame-aligned cuts");
        return Ok(None);
    };
    if cuts.len() < 2 {
        *skipped = Some("no useful split point");
        return Ok(None);
    }
    let chunks = chunks(project, &cuts)?;
    if chunks.len() < 2 {
        *skipped = Some("no useful split point");
        return Ok(None);
    }
    // A cut inside a clip makes `slice_range` start from a fractional source
    // frame, so the chunk renders frames the single export wouldn't.
    if !boundaries_on_frames(project, &chunks) {
        log::line("chunked export needs every cut on a source frame; using one encoder");
        *skipped = Some("chunks need frame-aligned cuts");
        return Ok(None);
    }

    let temporary_cache;
    let cache = if options.use_cache {
        state::cache_dir(project_path).join("export")
    } else {
        temporary_cache = tempfile::tempdir().context("bench export cache")?;
        temporary_cache.path().join("export")
    };
    fs::create_dir_all(&cache).context("create export cache")?;
    let cache = cache.as_path();

    // Each chunk is independent; the cache is keyed by the project, encode
    // settings and exact render window. A completed chunk from an interrupted
    // run is reused as-is.
    //
    // Chunk audio is PCM: lossless chunks carry no AAC priming, so boundaries
    // stay sample-exact. The final mux encodes AAC once.
    let mut spec = options.spec(&PathBuf::new());
    spec.audio = nle_ffmpeg::AudioCodec::Pcm;
    // A partial hardware failure must not leave the rest of the chunks on the
    // GPU: `concat` stream-copies, so mixing two encoder heads (VAAPI + x264)
    // keeps only the first stream's headers. Retry the whole run on CPU, and
    // key those chunks by their own spec so they are never reused as GPU ones.
    let (paths, encoder, fallback) = match render_all(project, cache, &spec, &chunks) {
        Ok(paths) => (paths, spec.encoder, false),
        Err(e) if spec.encoder.is_hardware() => {
            log::line(&format!("chunked export fell back to CPU: {e}"));
            let cpu = options.cpu_fallback(&spec);
            (
                render_all(project, cache, &cpu, &chunks)?,
                cpu.encoder,
                true,
            )
        }
        Err(e) => return Err(e),
    };

    // Measure the whole programme once and hand that one gain to the final
    // mux; the chunks stay a plain mix. A failed measurement falls back to
    // loudnorm (dynamic) rather than dropping the normalize.
    let gain = match spec.gain_db {
        Some(gain) => Some(gain),
        None => nle_ffmpeg::measure_normalize_gain(project)?,
    };
    let audio_post = nle_ffmpeg::audio_post_filter_with_gain(project, gain)?;
    concat(
        &paths,
        output,
        &project.timeline.end(),
        quiet,
        encoder,
        audio_post.as_deref(),
    )?;
    let shown = nle_ffmpeg::probe(output)?
        .format
        .duration
        .as_deref()
        .and_then(parse_f64)
        .map(|d| format!("{d:.2}"))
        .unwrap_or_else(|| "?".into());
    let fps = project.fps.unwrap_or(Seconds::from_integer(30));
    let frames = nle_ffmpeg::frame_count(output)
        .unwrap_or_else(|| (secs_f64(&project.timeline.end()) * secs_f64(&fps)).round() as i64);
    let fallback = if fallback { " · CPU fallback" } else { "" };
    let windows: Vec<nle_core::RenderWindow> = chunks
        .iter()
        .filter_map(|chunk| {
            let start = (secs_f64(&chunk.a) * secs_f64(&fps)).round() as i64;
            let end = (secs_f64(&chunk.b) * secs_f64(&fps)).round() as i64;
            (end > start).then_some(nle_core::RenderWindow {
                start_frame: start,
                frames: end - start,
                encoder: Some(encoder.label().to_string()),
            })
        })
        .collect();
    let report = write_report(project, output, frames, encoder, Some(windows));
    Ok(Some(format!(
        "✓ {}  ({} s · {} frames @ {}/{}) · {}{fallback} · {workers}-way{report}",
        output.display(),
        shown,
        frames,
        fps.numer(),
        fps.denom(),
        options.preset.unwrap_or_default().label(),
    )))
}

/// Render every chunk concurrently; the first error aborts the run (the other
/// workers are joined before it is returned).
fn render_all(
    project: &Project,
    cache: &Path,
    spec: &ExportSpec,
    chunks: &[Chunk],
) -> Result<Vec<PathBuf>> {
    std::thread::scope(|scope| {
        let mut handles = Vec::new();
        for chunk in chunks {
            handles.push(scope.spawn(move || render_chunk(project, cache, spec, chunk)));
        }
        handles
            .into_iter()
            .map(|h| h.join().expect("export worker panicked"))
            .collect()
    })
}

/// The sub-project a chunk renders: the timeline sliced to the chunk's
/// widened window, with audio post switched off. Audio post is a
/// whole-programme stage and runs once at the final mux; a chunk graph that
/// emitted loudnorm/fades would shape every chunk (and every seam) separately.
pub(super) fn chunk_project(project: &Project, chunk: &Chunk) -> Result<Project> {
    let timeline = project
        .timeline
        .slice_range(chunk.pre, chunk.post)
        .with_context(|| format!("slice {}..{}", fmt(&chunk.pre), fmt(&chunk.post)))?;
    let mut sub = project.clone();
    sub.timeline = timeline;
    chunk_inputs(sub.active_sequence_mut());
    Ok(sub)
}

/// The sequence state a chunk must not see: the playhead is session state and
/// audio post belongs to the final mux. Chunk graphs and their cache keys share
/// this so a future whole-programme setting cannot be cleared in one and
/// forgotten in the other.
pub(super) fn chunk_inputs(sequence: &mut Sequence) {
    sequence.playhead = Seconds::from_integer(0);
    sequence.audio = AudioSettings::default();
}

fn render_chunk(
    project: &Project,
    cache: &Path,
    spec: &ExportSpec,
    chunk: &Chunk,
) -> Result<PathBuf> {
    let hash = chunk_hash(project, spec, chunk);
    let path = cache.join(format!("{hash:016x}.mkv"));
    if usable_chunk(&path) {
        return Ok(path);
    }

    let sub = chunk_project(project, chunk)?;
    let offset = chunk.a - chunk.pre;
    let duration = chunk.b - chunk.a;
    // Render into a unique temp file and rename only on success: a killed
    // export must not leave a short file that a resume mistake treats as done.
    let temp = tempfile::Builder::new()
        .prefix(&format!("{hash:016x}.tmp-"))
        .suffix(".mkv")
        .tempfile_in(cache)
        .context("chunk temp file")?;
    let render = ExportSpec {
        output: temp.path().to_path_buf(),
        ..spec.clone()
    };

    export_range_quiet(&sub, &render, offset, duration)?;
    fs::rename(temp.path(), &path).with_context(|| format!("publish chunk {}", path.display()))?;
    Ok(path)
}

fn usable_chunk(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|m| m.len() > 0) && nle_ffmpeg::probe(path).is_ok()
}

fn concat(
    paths: &[PathBuf],
    output: &Path,
    total: &Seconds,
    quiet: bool,
    encoder: Encoder,
    audio_post: Option<&str>,
) -> Result<()> {
    let video = tempfile::Builder::new()
        .suffix(".mkv")
        .tempfile()
        .context("concat temp file")?;
    let mut list = tempfile::NamedTempFile::new()?;
    for path in paths {
        let path = fs::canonicalize(path).unwrap_or_else(|_| path.clone());
        let escaped = path.display().to_string().replace('\'', r"'\''");
        writeln!(list, "file '{escaped}'")?;
    }
    list.flush()?;
    let args = vec![
        "-y".into(),
        "-f".into(),
        "concat".into(),
        "-safe".into(),
        "0".into(),
        "-i".into(),
        local_path_arg(list.path()),
        "-c".into(),
        "copy".into(),
        "--".into(),
        local_path_arg(video.path()),
    ];
    run_ffmpeg_opt(&args, !quiet).context("concat export chunks")?;

    let mut args = vec![
        "-y".into(),
        "-i".into(),
        local_path_arg(video.path()),
        "-map".into(),
        "0:v:0".into(),
        "-map".into(),
        "0:a:0".into(),
        "-c:v".into(),
        "copy".into(),
    ];
    // The joined PCM is decoded once here and shaped over the whole
    // programme, then encoded AAC once — never per chunk.
    if let Some(chain) = audio_post {
        args.push("-af".into());
        args.push(chain.to_string());
    }
    args.push("-c:a".into());
    args.push("aac".into());
    args.push("-b:a".into());
    args.push("192k".into());
    args.push("-t".into());
    args.push(format!("{:.6}", secs_f64(total)));
    if matches!(
        output.extension().and_then(|e| e.to_str()),
        Some("mp4" | "mov" | "m4v")
    ) {
        // The chunks are Matroska and their tags don't survive the stream
        // copy; re-tag HEVC as `hvc1` (Apple players reject `hev1`).
        if encoder == Encoder::X265 {
            args.push("-tag:v".into());
            args.push("hvc1".into());
        }
        args.push("-movflags".into());
        args.push("+faststart".into());
    }
    args.push("--".into());
    args.push(local_path_arg(output));
    run_ffmpeg_opt(&args, !quiet).context("mux export chunks")?;
    Ok(())
}
