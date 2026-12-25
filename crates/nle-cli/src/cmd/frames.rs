//! `nile frames`: source stills as numbered PPM files plus a JSON manifest.
//!
//! The stills are **evidence**, not analysis state: the caller names an output
//! directory and owns it. The packed pixels come from the same
//! [`nle_ffmpeg::sampling::SampleCache`] the analyzers use, so a window that
//! was already sampled (and cached) costs no second decode and the manifest
//! can record the exact cache key it came from.
//!
//! PPM (P6) is written by hand: it is a header, then tightly packed RGB24 —
//! the sampler's own format, so no image crate is needed and an expert's
//! Python/Pillow contact sheet reads it directly.

use nle_store::prelude::*;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use nle_core::analysis::SourceSignature;
use nle_core::timeline::{Segment, TrackKind, offset_of_source};
use nle_core::{Project, Seconds, frame_of, secs_f64};
use nle_ffmpeg::sampling::{FrameMode, FrameSpec, SampleCache, SampleMeta};

use crate::{analysis, parse_fps_arg, say};

/// The manifest schema. A new shape means a new number, never a migration.
pub(crate) const EVIDENCE_VERSION: u32 = 2;

/// The most stills one run may write. Evidence is a contact-sheet input, not
/// an export: a thousand stills is already a very long review.
pub(crate) const MAX_EVIDENCE_FRAMES: u64 = 1_000;

/// The most PPM bytes one run may write. The sampler packs the whole window
/// into one cache entry and refuses more than `MAX_SAMPLE_BYTES` (256 MiB), so
/// evidence shares that ceiling; at 1080p that is ~43 stills.
pub(crate) const MAX_EVIDENCE_BYTES: u64 =
    if nle_ffmpeg::sampling::MAX_SAMPLE_BYTES < 2 * 1024 * 1024 * 1024 {
        nle_ffmpeg::sampling::MAX_SAMPLE_BYTES
    } else {
        2 * 1024 * 1024 * 1024
    };

/// `nile frames --asset N …` arguments, already parsed by clap.
pub(crate) struct FramesArgs<'a> {
    pub(crate) asset: Option<u32>,
    pub(crate) file: Option<&'a Path>,
    pub(crate) clip: Option<u32>,
    pub(crate) sequence: Option<u32>,
    pub(crate) start: Option<&'a str>,
    pub(crate) duration: Option<&'a str>,
    pub(crate) fps: Option<&'a str>,
    pub(crate) width: Option<u32>,
    pub(crate) height: Option<u32>,
    pub(crate) out: Option<&'a Path>,
    pub(crate) cache: bool,
    pub(crate) refresh: bool,
    pub(crate) manifest: Option<&'a Path>,
}

/// A clip resolved to its source span and timeline position.
struct ClipWindow {
    sequence: u32,
    id: u32,
    asset: u32,
    asset_in: Seconds,
    asset_out: Seconds,
    timeline_start: Seconds,
    timeline_end: Seconds,
    speed: Seconds,
}

impl ClipWindow {
    fn source_duration(&self) -> Seconds {
        self.asset_out - self.asset_in
    }
}

/// Find a clip by its sequence-wide id and resolve its source/timeline span.
/// Segment ids repeat across sequences, so `sequence` selects which one
/// (default: the active sequence); the cache key already carries `seq-N`.
fn clip_window(project: &Project, id: u32, sequence: Option<u32>) -> Result<ClipWindow> {
    let sequence = match sequence {
        Some(id) => project
            .sequence(id)
            .with_context(|| format!("no sequence #{id}"))?,
        None => project.active_sequence(),
    };
    for track in &sequence.timeline.tracks {
        if track.kind != TrackKind::Video {
            continue;
        }
        for (index, segment) in track.segments.iter().enumerate() {
            if let Segment::Clip(clip) = segment
                && clip.id == id
            {
                let start = track.start_of(index);
                return Ok(ClipWindow {
                    sequence: sequence.id,
                    id,
                    asset: clip.asset,
                    asset_in: clip.asset_in,
                    asset_out: clip.asset_out,
                    timeline_start: start,
                    timeline_end: start + clip.duration(),
                    speed: clip.speed,
                });
            }
        }
    }
    bail!(
        "clip #{id} is not on a video track in sequence #{}",
        sequence.id
    )
}

/// Write one source window's stills and manifest; print the manifest path.
pub(crate) fn cmd_frames(project_path: &Path, args: FramesArgs<'_>) -> Result<()> {
    let project = Project::load(project_path)?;
    // clap's `requires` is bypassed when `--clip` conflicts with the other
    // targets, so enforce the pairing here (like `--cache`).
    if args.sequence.is_some() && args.clip.is_none() {
        bail!("--sequence needs --clip (it selects the clip's sequence)");
    }
    let clip = args
        .clip
        .map(|id| clip_window(&project, id, args.sequence))
        .transpose()?;
    if clip.is_some() && (args.start.is_some() || args.duration.is_some()) {
        bail!("--clip fixes --start/--duration to the clip's source span");
    }
    // The cache entry's manifest is its authority; moving it elsewhere would
    // leave `cache/visual/seq-N-clip-N/` without one. `--manifest` stays for
    // explicit `--out` runs.
    if args.cache && args.manifest.is_some() {
        bail!("--manifest cannot move the cache manifest; the entry owns manifest.json");
    }
    let source = if let Some(clip) = &clip {
        let media = project
            .asset(clip.asset)
            .with_context(|| format!("asset #{} is not in the media pool", clip.asset))?;
        analysis::AnalysisSource::from_asset(media, project.fps)
    } else {
        match (args.asset, args.file) {
            (Some(id), None) => {
                let media = project
                    .asset(id)
                    .with_context(|| format!("asset #{id} is not in the media pool"))?;
                analysis::AnalysisSource::from_asset(media, project.fps)
            }
            (None, Some(path)) => analysis::AnalysisSource::from_file(path, project.fps)?,
            _ => bail!("pass exactly one of --asset, --file or --clip"),
        }
    };
    let spec = if let Some(clip) = &clip {
        analysis::frame_spec(
            &source,
            Some(clip.asset_in),
            Some(clip.source_duration()),
            args.fps.map(parse_fps_arg).transpose()?,
            args.width,
            args.height,
        )?
    } else {
        analysis::frame_spec(
            &source,
            parse_opt_time(args.start, "--start")?,
            parse_opt_time(args.duration, "--duration")?,
            args.fps.map(parse_fps_arg).transpose()?,
            args.width,
            args.height,
        )?
    };
    check_evidence_budget(&spec)?;

    let cache = SampleCache::new(analysis::sample_cache_dir(project_path));
    let (sample, entry) = cache
        .frames_entry(&spec)
        .with_context(|| format!("sampling {}", source.path.display()))?;
    let meta: SampleMeta = serde_json::from_slice(
        &fs::read(entry.meta_path())
            .with_context(|| format!("reading {}", entry.meta_path().display()))?,
    )
    .with_context(|| format!("parsing {}", entry.meta_path().display()))?;

    // Create the output only once there is something to write: a sampling
    // failure must leave the filesystem untouched.
    if args.cache && clip.is_none() {
        bail!("--cache needs --clip (the visual cache is keyed by clip)");
    }
    let cache_dir = if args.cache {
        let clip = clip.as_ref().context("--cache needs --clip")?;
        Some(visual_cache_dir(project_path).join(format!("seq-{}-clip-{}", clip.sequence, clip.id)))
    } else {
        None
    };
    if args.refresh
        && let Some(dir) = &cache_dir
    {
        let _ = fs::remove_dir_all(dir);
    }
    let out = prepare_dir(
        cache_dir
            .as_deref()
            .or(args.out)
            .context("clap requires --out or --cache")?,
    )?;
    let manifest_path = match args.manifest {
        Some(path) => prepare_file(path)?,
        None => out.join("manifest.json"),
    };

    let width = sample.width();
    let height = sample.height();
    let digits = frame_digits(sample.frame_count());
    let source_fps = source.fps.unwrap_or_else(|| match &spec.mode {
        FrameMode::Grid { fps, .. } => *fps,
        FrameMode::Indices { .. } => Seconds::from_integer(1),
    });
    let mut frames = Vec::with_capacity(sample.frame_count());
    for index in 0..sample.frame_count() {
        let file = format!("frame_{index:0width$}.ppm", width = digits);
        let rgb = sample
            .frame(index)
            .context("a frame inside the packed sample")?;
        write_ppm(&out.join(&file), width, height, rgb)?;
        let time = sample.time(index).context("a time per packed frame")?;
        let source_frame = frame_of(Some(&source_fps), secs_f64(time)).max(0) as u64;
        let (timeline_time, timeline_frame) = match &clip {
            Some(clip) => {
                // One position definition with the annotation resolver, on
                // the clip's own sequence; the fallback only covers a clip
                // that vanished between planning and writing.
                let owning = project
                    .sequence(clip.sequence)
                    .unwrap_or_else(|| project.active_sequence());
                let timeline =
                    nle_core::timeline::clip_position(&owning.timeline.tracks, clip.id, *time)
                        .unwrap_or_else(|| {
                            clip.timeline_start + offset_of_source(clip.asset_in, clip.speed, *time)
                        });
                (
                    Some(rational(&timeline)),
                    Some(frame_of(owning.fps.as_ref(), secs_f64(&timeline)).max(0) as u64),
                )
            }
            None => (None, None),
        };
        frames.push(ManifestFrame {
            index: index as u64,
            time: rational(time),
            source_frame,
            timeline_time,
            timeline_frame,
            file,
            bytes: ppm_len(width, height)?,
        });
    }

    let manifest = Manifest {
        version: EVIDENCE_VERSION,
        format: "ppm",
        clip: clip.as_ref().map(|clip| ManifestClip {
            sequence: clip.sequence,
            id: clip.id,
            asset: clip.asset,
            source_in: rational(&clip.asset_in),
            source_out: rational(&clip.asset_out),
            timeline_start: rational(&clip.timeline_start),
            timeline_end: rational(&clip.timeline_end),
            speed: rational(&clip.speed),
        }),
        source: source_signature(&meta),
        sample: ManifestSample {
            version: meta.version,
            key: entry.key(),
            params: entry.params(),
        },
        grid: ManifestGrid::of(&spec, sample.width(), sample.height()),
        frames,
    };
    let bytes = serde_json::to_vec(&manifest).context("encoding the manifest")?;
    write_atomic(&manifest_path, &bytes)?;
    // Only the cache entry is ours to prune; a user's `--out` directory may
    // hold unrelated `frame_*.ppm` files.
    if args.cache {
        prune_stale_frames(&out, &manifest.frames)?;
    }
    say!("{}", manifest_path.display());
    Ok(())
}

/// The project's agent-facing visual cache root (`cache/visual/`).
pub(crate) fn visual_cache_dir(project_path: &Path) -> PathBuf {
    nle_store::state::cache_dir(project_path).join("visual")
}

/// Prune whole `seq-N-clip-N/` cache entries older than `max_age`. The
/// entries are directories, so the flat-file proxy sweep cannot see them.
pub(crate) fn prune_visual(
    project_path: &Path,
    max_age: std::time::Duration,
    dry_run: bool,
) -> std::io::Result<crate::proxy::PruneReport> {
    let dir = visual_cache_dir(project_path);
    let mut report = crate::proxy::PruneReport::default();
    let entries = match fs::read_dir(&dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(report),
        Err(error) => return Err(error),
    };
    let now = std::time::SystemTime::now();
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        // Never follow a link out of the cache.
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.file_type().is_dir() {
            continue;
        }
        let size = dir_size(&path).unwrap_or(0);
        let age = meta
            .modified()
            .ok()
            .and_then(|m| now.duration_since(m).ok())
            .unwrap_or_default();
        if age <= max_age {
            report.kept += 1;
            report.kept_bytes += size;
            continue;
        }
        if !dry_run && fs::remove_dir_all(&path).is_err() {
            report.failed += 1;
            continue;
        }
        report.removed += 1;
        report.bytes += size;
    }
    Ok(report)
}

fn dir_size(dir: &Path) -> std::io::Result<u64> {
    let mut bytes: u64 = 0;
    for entry in fs::read_dir(dir)? {
        let entry = entry?;
        let meta = entry.metadata()?;
        if meta.is_file() {
            bytes = bytes.saturating_add(meta.len());
        }
    }
    Ok(bytes)
}

/// Remove `frame_*.ppm` files a previous longer run left behind. Only the
/// exact evidence prefix is touched; the manifest is authoritative.
fn prune_stale_frames(out: &Path, frames: &[ManifestFrame]) -> Result<()> {
    let keep: std::collections::BTreeSet<&str> = frames.iter().map(|f| f.file.as_str()).collect();
    let entries = match std::fs::read_dir(out) {
        Ok(entries) => entries,
        Err(_) => return Ok(()),
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let Some(name) = name.to_str() else { continue };
        if name.starts_with("frame_") && name.ends_with(".ppm") && !keep.contains(name) {
            std::fs::remove_file(entry.path())
                .with_context(|| format!("removing stale {}", entry.path().display()))?;
        }
    }
    Ok(())
}

/// Refuse a window before any sampling: the stills are 3 bytes per pixel plus a
/// small header, and filling a disk is worse than a clear refusal.
fn check_evidence_budget(spec: &FrameSpec) -> Result<()> {
    let frame_count = spec.frame_count();
    if frame_count == 0 {
        bail!("the window is shorter than one frame at this fps");
    }
    if frame_count > MAX_EVIDENCE_FRAMES {
        bail!(
            "{} frames would be written (limit {MAX_EVIDENCE_FRAMES}); use a shorter --duration or a lower --fps",
            frame_count
        );
    }
    let bytes = frame_count
        .checked_mul(ppm_len(spec.width, spec.height)?)
        .context("the still set length overflows")?;
    if bytes > MAX_EVIDENCE_BYTES {
        bail!(
            "{frame_count} frames at {}×{} need {bytes} bytes (limit {MAX_EVIDENCE_BYTES}); use a smaller --width/--height or fewer frames",
            spec.width,
            spec.height
        );
    }
    Ok(())
}

/// One PPM file's exact byte count: the header plus tightly packed RGB24.
fn ppm_len(width: u32, height: u32) -> Result<u64> {
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(3))
        .context("the still geometry overflows")?;
    let header = format!("P6\n{width} {height}\n255\n");
    Ok(pixels + header.len() as u64)
}

/// At least four digits, so a lexical directory listing is presentation order.
fn frame_digits(frames: usize) -> usize {
    frames.saturating_sub(1).to_string().len().max(4)
}

/// Write `dir/frame_0000.ppm` through a sibling temp and a rename, so a crash
/// never leaves a half-written still under the name the manifest lists.
fn write_ppm(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<()> {
    let pixels = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|pixels| pixels.checked_mul(3))
        .context("the still geometry overflows")?;
    if rgb.len() as u64 != pixels {
        bail!(
            "a packed frame is {} bytes, its {}×{} geometry needs {pixels}",
            rgb.len(),
            width,
            height
        );
    }
    let mut bytes = format!("P6\n{width} {height}\n255\n").into_bytes();
    bytes.extend_from_slice(rgb);
    write_atomic(path, &bytes)
}

/// A temp file beside `path`, then an atomic rename. The temp name keeps the
/// target's extension so an interrupted run leaves an obvious `.tmp` file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let name = path
        .file_name()
        .with_context(|| format!("{} is not a file path", path.display()))?;
    let mut tmp_name = name.to_os_string();
    tmp_name.push(format!(".tmp-{}", std::process::id()));
    let tmp = path.with_file_name(tmp_name);
    let write = || -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    };
    match write() {
        Ok(()) => Ok(()),
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            Err(error).with_context(|| format!("writing {}", path.display()))
        }
    }
}

/// Make `dir` absolute and create it; an existing plain file is a refusal.
fn prepare_dir(dir: &Path) -> Result<PathBuf> {
    let dir = std::path::absolute(dir)
        .with_context(|| format!("resolving output directory {}", dir.display()))?;
    if dir.exists() && !dir.is_dir() {
        bail!("--out {} is not a directory", dir.display());
    }
    fs::create_dir_all(&dir)
        .with_context(|| format!("creating the output directory {}", dir.display()))?;
    Ok(dir)
}

/// Make a manifest path absolute and create its parent. The manifest may live
/// outside the frame directory, so an explicit `--manifest` is honoured.
fn prepare_file(path: &Path) -> Result<PathBuf> {
    let path = std::path::absolute(path)
        .with_context(|| format!("resolving the manifest path {}", path.display()))?;
    if path.exists() && path.is_dir() {
        bail!("--manifest {} is a directory", path.display());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    }
    Ok(path)
}

fn parse_opt_time(value: Option<&str>, flag: &str) -> Result<Option<Seconds>> {
    value
        .map(|value| {
            nle_core::parse_time(value)
                .with_context(|| format!("invalid {flag} {value:?} (try 1.5 or 0:00:01.500)"))
        })
        .transpose()
}

fn rational(value: &Seconds) -> String {
    format!("{}/{}", value.numer(), value.denom())
}

/// The source file's recorded signature. It is a snapshot: a still set whose
/// media has since moved is still readable, exactly like a product.
fn source_signature(meta: &SampleMeta) -> SourceSignature {
    SourceSignature {
        source: meta.source.clone(),
        source_arg: meta.source_arg.clone(),
        source_size: meta.source_size,
        source_mtime_secs: meta.source_mtime_secs,
        source_mtime_nanos: meta.source_mtime_nanos,
    }
}

/// The manifest. It is authoritative for the set: `frames[i].file` names the
/// still for sample frame `i`, and `grid` says which source times it covers.
#[derive(Debug, serde::Serialize)]
struct Manifest<'a> {
    version: u32,
    format: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    clip: Option<ManifestClip>,
    source: SourceSignature,
    sample: ManifestSample<'a>,
    grid: ManifestGrid,
    frames: Vec<ManifestFrame>,
}

#[derive(Debug, serde::Serialize)]
struct ManifestClip {
    sequence: u32,
    id: u32,
    asset: u32,
    source_in: String,
    source_out: String,
    timeline_start: String,
    timeline_end: String,
    speed: String,
}

#[derive(Debug, serde::Serialize)]
struct ManifestSample<'a> {
    version: u32,
    key: &'a str,
    params: &'a str,
}

#[derive(Debug, serde::Serialize)]
struct ManifestGrid {
    start: String,
    duration: String,
    fps: String,
    width: u32,
    height: u32,
}

impl ManifestGrid {
    /// `nile frames` only ever builds a grid; an index request has no duration
    /// or fps to record, so the mode is matched rather than assumed.
    fn of(spec: &FrameSpec, width: u32, height: u32) -> Self {
        let FrameMode::Grid {
            start,
            duration,
            fps,
        } = &spec.mode
        else {
            unreachable!("`nile frames` builds a grid request");
        };
        Self {
            start: rational(start),
            duration: rational(duration),
            fps: rational(fps),
            width,
            height,
        }
    }
}

#[derive(Debug, serde::Serialize)]
struct ManifestFrame {
    index: u64,
    time: String,
    source_frame: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline_time: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    timeline_frame: Option<u64>,
    file: String,
    bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid() -> FrameSpec {
        FrameSpec {
            source: PathBuf::from("/media/x.mp4"),
            mode: FrameMode::Grid {
                start: Seconds::from_integer(0),
                duration: Seconds::from_integer(1),
                fps: Seconds::from_integer(5),
            },
            width: 32,
            height: 24,
        }
    }

    #[test]
    fn the_budget_refuses_before_sampling_and_names_the_shape() {
        assert!(check_evidence_budget(&grid()).is_ok());

        let mut too_many = grid();
        if let FrameMode::Grid { duration, .. } = &mut too_many.mode {
            *duration = Seconds::from_integer(MAX_EVIDENCE_FRAMES as i64 + 1);
        }
        let error = check_evidence_budget(&too_many).unwrap_err().to_string();
        assert!(error.contains("5005"), "{error}");
        assert!(error.contains("1000"), "{error}");
        assert!(error.contains("--duration"), "{error}");

        // Few frames at a huge geometry hit the byte cap instead.
        let mut huge = grid();
        huge.width = 8_192;
        huge.height = 8_192;
        if let FrameMode::Grid { duration, fps, .. } = &mut huge.mode {
            *duration = Seconds::from_integer(1);
            *fps = Seconds::from_integer(60);
        }
        let error = check_evidence_budget(&huge).unwrap_err().to_string();
        assert!(error.contains("limit"), "{error}");
        assert!(error.contains("--width"), "{error}");
    }

    #[test]
    fn ppm_length_is_header_plus_rgb() {
        let header = "P6\n2 3\n255\n".len() as u64;
        assert_eq!(ppm_len(2, 3).unwrap(), header + 2 * 3 * 3);
        assert_eq!(frame_digits(5), 4);
        assert_eq!(frame_digits(10_000), 4, "last index 9999");
        assert_eq!(frame_digits(100_001), 6, "last index 100000");
    }

    #[test]
    fn the_manifest_records_exact_times_and_geometry() {
        let grid = ManifestGrid::of(&grid(), 32, 24);
        assert_eq!(grid.start, "0/1");
        assert_eq!(grid.fps, "5/1");
        assert_eq!((grid.width, grid.height), (32, 24));
        assert_eq!(rational(&Seconds::new(1, 5)), "1/5");
    }

    #[test]
    fn stale_stills_are_pruned_but_other_files_survive() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("frame_0000.ppm"), b"old").unwrap();
        std::fs::write(dir.path().join("frame_0009.ppm"), b"old").unwrap();
        std::fs::write(dir.path().join("notes.txt"), b"keep").unwrap();
        let frames = vec![ManifestFrame {
            index: 0,
            time: "0/1".into(),
            source_frame: 0,
            timeline_time: None,
            timeline_frame: None,
            file: "frame_0000.ppm".into(),
            bytes: 3,
        }];
        prune_stale_frames(dir.path(), &frames).unwrap();
        assert!(dir.path().join("frame_0000.ppm").exists());
        assert!(!dir.path().join("frame_0009.ppm").exists());
        assert!(dir.path().join("notes.txt").exists());
    }

    #[test]
    #[allow(clippy::assertions_on_constants)]
    fn the_evidence_cap_fits_one_sample() {
        assert!(MAX_EVIDENCE_BYTES <= nle_ffmpeg::sampling::MAX_SAMPLE_BYTES);
    }
}
