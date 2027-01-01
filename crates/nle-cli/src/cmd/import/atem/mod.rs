//! `nile import-atem`: build a project from an ATEM switcher-state log.
//!
//! The log is JSON-lines: a header carries `sources[]` + `masterTimecode`,
//! then one record per state change with `mixEffectBlocks[0]` (`source`,
//! `onAir`). A long take is split into numbered parts; each part's header
//! re-declares the camera media with that part's own start timecode. A
//! mid-log re-declaration of a single input is *not* a new part. Parts are
//! concatenated onto one show timeline.
//!
//! This is the `extractFromSwitcherLog` port from clipgen; the log alone is
//! authoritative for cuts, while `--manifest` (a clipgen `manifest.json`)
//! supplies ISOs and part lengths when a part has no off-air marker.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::Value;

use nle_core::time::{checked_add, frames_to_seconds, whole_frames};
use nle_core::timeline::{Clip, Gap, Segment, Timeline, TrackKind};
use nle_core::{MediaPart, Project, Seconds};
use nle_ffmpeg::probe;

use super::super::project::save_and_reset_history;
use super::{CommandReport, append_timeline, prepare_import, settle_video_size};
use crate::parse_fps_arg;

use nle_core::atem::{
    Cut, Log, Session, log_video_mode_fps, manifest_iso_file, manifest_part_frames,
    manifest_program_frames, manifest_timeline_fps, parse_cam, parse_log,
};
mod dve;
// ------------------------------------------------------------ build

/// A resolved source file.
struct Resolved {
    path: PathBuf,
    cam: u32,
}

pub(crate) struct AtemImport<'a> {
    pub project: &'a Path,
    pub file: &'a Path,
    pub media: Option<&'a Path>,
    pub manifest: Option<&'a Path>,
    pub maps: &'a [String],
    pub fps: Option<&'a str>,
    pub audio: Option<&'a Path>,
    pub no_audio: bool,
    pub append: bool,
    pub track: Option<usize>,
    pub size: Option<&'a str>,
    pub force: bool,
}

pub(crate) fn cmd_import_atem(args: AtemImport<'_>) -> Result<()> {
    import_atem_work(args).map(|r| r.print())
}

/// Read a switcher log as UTF-8, giving binary Resolve `.drp` archives the
/// OTIO handoff hint instead of a raw UTF-8 error.
fn read_log_text(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("reading {}", path.display()))?;
    match String::from_utf8(bytes) {
        Ok(text) => Ok(text),
        Err(_)
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("drp")) =>
        {
            bail!(
                "{} is not an ATEM switcher-state .drp log; it looks like a binary DaVinci Resolve project. Import it in Resolve and export OpenTimelineIO, then use `nile import-otio`",
                path.display()
            )
        }
        Err(_) => bail!(
            "reading {}: not valid UTF-8 ATEM switcher-state JSON lines",
            path.display()
        ),
    }
}

fn import_atem_work(args: AtemImport<'_>) -> Result<CommandReport> {
    if args.track.is_some() && !args.append {
        bail!("--track needs --append");
    }
    let (guard, mut project) = prepare_import(args.project, args.append, args.force)?;
    let text = read_log_text(args.file)?;
    let show_dir = args.file.parent().unwrap_or(Path::new("."));
    let auto_manifest = show_dir.join(".clipgen").join("manifest.json");
    let manifest_path = args
        .manifest
        .map(Path::to_path_buf)
        .or_else(|| auto_manifest.exists().then_some(auto_manifest));
    let manifest_dir = manifest_path.as_deref().and_then(Path::parent);
    let manifest = manifest_path
        .as_deref()
        .map(|path| {
            let text = std::fs::read_to_string(path)
                .with_context(|| format!("reading {}", path.display()))?;
            serde_json::from_str::<Value>(&text)
                .with_context(|| format!("parsing {}", path.display()))
        })
        .transpose()?;

    let manifest_rate = manifest.as_ref().and_then(manifest_timeline_fps);
    let header_rate = log_video_mode_fps(&text);
    let fps = if let Some(arg) = args.fps {
        parse_fps_arg(arg)?
    } else if args.append
        && let Some(project_fps) = project.fps
    {
        project_fps
    } else if let Some(rate) = manifest_rate {
        rate
    } else if let Some(rate) = header_rate {
        rate
    } else {
        bail!("no frame rate known — pass --fps or use a log with a videoMode header")
    };
    if args.append
        && let Some(project_fps) = project.fps
        && project_fps != fps
    {
        bail!(
            "--append keeps the project's frame rate ({}/{}); --fps would rebuild the grid",
            project_fps.numer(),
            project_fps.denom()
        );
    }
    if project.fps.is_none() {
        project.fps = Some(fps);
    }

    let log = parse_log(&text, fps).with_context(|| format!("parsing {}", args.file.display()))?;
    let maps = parse_maps(args.maps)?;
    let media_dir = args.media;

    let mut next_clip = 1u32;
    let mut timeline = Timeline::new();
    let mut groups: BTreeMap<u32, Vec<MediaPart>> = BTreeMap::new();
    let mut notes = Vec::new();
    let mut timeline_start = Seconds::from_integer(0);
    let mut session_offsets = Vec::with_capacity(log.sessions.len());

    for session in &log.sessions {
        let mut offset = timeline_start;
        let cuts = &session.cuts;
        for (i, cut) in cuts.iter().enumerate() {
            let start = cut.frames;
            let end = cuts.get(i + 1).map_or(session.end, |c| Some(c.frames));
            let Some(end) = end else {
                if !cut_is_camera(&log, cut) {
                    let end = manifest_program_frames(manifest.as_ref(), session.part, fps)
                        .and_then(|frames| session.start.checked_add(frames))
                        .unwrap_or(start);
                    if end > start {
                        record_graphic_gap(
                            &mut timeline,
                            &mut offset,
                            seconds_between(start, end, fps)?,
                            &cut_name(&log, cut),
                            &mut notes,
                        )?;
                    } else {
                        notes.push(format!(
                            "warning: {} has no off-air marker or part length; skipped",
                            cut_name(&log, cut)
                        ));
                    }
                    continue;
                }
                // The part never went off air and has no next cut: use the
                // camera file's own length as the tail fallback.
                let resolved = resolve_source(
                    &log,
                    session,
                    cut.source,
                    show_dir,
                    media_dir,
                    &maps,
                    manifest.as_ref(),
                    manifest_dir,
                )?;
                let asset = probe_cached(&mut project, &resolved.path)?;
                let media_frames = project
                    .asset(asset)
                    .and_then(|a| a.duration())
                    .map(|d| (nle_core::secs_f64(&d) * nle_core::secs_f64(&fps)).round() as i64);
                let part_frames = shorter_frames(
                    manifest_part_frames(manifest.as_ref(), session.part, fps),
                    media_frames,
                    session.start,
                );
                let fallback = part_frames
                    .filter(|f| *f > 0)
                    .and_then(|f| session.start.checked_add(f))
                    .unwrap_or(start);
                if fallback <= start {
                    notes.push(format!(
                        "warning: part {} cut at {} has no end and no media length; skipped",
                        session.part,
                        nle_core::format_seconds(&seconds_between(session.start, start, fps)?)
                    ));
                    continue;
                }
                let clip = clip_for(&mut next_clip, asset, start, fallback, session.start, fps)?;
                push_clip(&mut timeline, clip);
                groups.entry(resolved.cam).or_default().push(group_part(
                    asset,
                    offset,
                    start,
                    fallback,
                    session.start,
                    fps,
                )?);
                offset = advance_offset(offset, seconds_between(start, fallback, fps)?)?;
                continue;
            };
            if end <= start {
                continue;
            }
            if !cut_is_camera(&log, cut) {
                record_graphic_gap(
                    &mut timeline,
                    &mut offset,
                    seconds_between(start, end, fps)?,
                    &cut_name(&log, cut),
                    &mut notes,
                )?;
                continue;
            }
            let resolved = resolve_source(
                &log,
                session,
                cut.source,
                show_dir,
                media_dir,
                &maps,
                manifest.as_ref(),
                manifest_dir,
            )?;
            let asset = probe_cached(&mut project, &resolved.path)?;
            let clip = clip_for(&mut next_clip, asset, start, end, session.start, fps)?;
            push_clip(&mut timeline, clip);
            groups.entry(resolved.cam).or_default().push(group_part(
                asset,
                offset,
                start,
                end,
                session.start,
                fps,
            )?);
            offset = advance_offset(offset, seconds_between(start, end, fps)?)?;
        }
        session_offsets.push(timeline_start);
        timeline_start = offset;
    }
    if timeline.tracks[0].segments.is_empty() {
        bail!("switcher log produced no video cuts");
    }

    let inferred = first_video_size(&project, &timeline);
    settle_video_size(&mut project, args.append, args.size, inferred)?;
    let canvas = project
        .video
        .as_ref()
        .map_or((1920, 1080), |v| (v.width, v.height));
    dve::add_overlay_tracks(
        &mut project,
        &mut timeline,
        &mut next_clip,
        &log,
        &session_offsets,
        show_dir,
        media_dir,
        &maps,
        manifest.as_ref(),
        manifest_dir,
        fps,
        canvas,
        &mut notes,
    )?;

    let audio = resolve_audio(args.audio, args.no_audio, show_dir);
    add_audio_track(
        &mut project,
        &mut timeline,
        &mut next_clip,
        &audio,
        fps,
        &mut notes,
    )?;
    let append_offset = if args.append {
        project.timeline.end()
    } else {
        Seconds::from_integer(0)
    };
    if args.append {
        append_timeline(&mut project, timeline, args.track)?;
    } else {
        project.timeline = timeline;
    }

    add_camera_groups(&mut project, groups, append_offset, &mut notes)?;

    for n in nle_core::edit::clamp_project(&mut project) {
        notes.push(format!("warning: {n}"));
    }
    project.validate()?;
    save_and_reset_history(&project, args.project, Some(&guard))?;
    let clips = project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .filter(|s| matches!(s, Segment::Clip(_)))
        .count();
    let action = if args.append { "appended" } else { "imported" };
    let mut report = CommandReport::new(format!(
        "✓ {} — {} {} session(s), {} clip(s), {} asset(s)",
        args.project.display(),
        action,
        log.sessions.len(),
        clips,
        project.media.len()
    ));
    report.warnings = notes;
    Ok(report)
}

fn add_camera_groups(
    project: &mut Project,
    groups: BTreeMap<u32, Vec<MediaPart>>,
    append_offset: Seconds,
    notes: &mut Vec<String>,
) -> Result<()> {
    for (cam, mut parts) in groups {
        parts.sort_by_key(|p| p.group_start);
        for part in &mut parts {
            part.group_start = checked_add(&append_offset, &part.group_start)
                .context("group start overflows in the switcher log")?;
        }
        if let Err(error) = project.add_group(format!("CAM {cam}"), parts) {
            notes.push(format!("warning: CAM {cam} media group skipped: {error}"));
        }
    }
    Ok(())
}

/// Programme audio for the import: `--audio` wins, `--no-audio` disables the
/// default, otherwise the show's MIC 1 stems beside the log in part order
/// (empty when there are none: video only).
fn resolve_audio(explicit: Option<&Path>, no_audio: bool, show_dir: &Path) -> Vec<PathBuf> {
    if no_audio {
        return Vec::new();
    }
    match explicit {
        Some(path) => vec![path.to_path_buf()],
        None => discover_mic_1_stems(show_dir),
    }
}

/// The show's MIC 1 stems: non-hidden `*.wav` files in `Audio Source Files/`
/// beside the log whose stem ends in `MIC 1` (part 1) or `MIC 1 <part>`, so
/// `MIC 10` and copies never match. Sorted by part number (first path wins a
/// duplicate part), then filename. No directory or no match is video only.
fn discover_mic_1_stems(show_dir: &Path) -> Vec<PathBuf> {
    let mut parts: Vec<(u32, PathBuf)> = std::fs::read_dir(show_dir.join("Audio Source Files"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok().map(|e| e.path()))
        .filter(|path| path.is_file() && !is_hidden(path) && is_wav(path))
        .filter_map(|path| mic_1_part(&path).map(|part| (part, path)))
        .collect();
    parts.sort();
    parts.dedup_by_key(|(part, _)| *part);
    parts.into_iter().map(|(_, path)| path).collect()
}

/// The part number when the stem ends in `MIC 1` (part 1) or `MIC 1 <digits>`;
/// any other trailing token (a copy suffix, another name) is not a part.
fn mic_1_part(path: &Path) -> Option<u32> {
    let tokens = stem_tokens(path)?;
    let n = tokens.len();
    if n >= 3 && tokens[n - 3] == "mic" && tokens[n - 2] == "1" {
        return tokens[n - 1].parse().ok();
    }
    (n >= 2 && tokens[n - 2] == "mic" && tokens[n - 1] == "1").then_some(1)
}

fn is_hidden(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'))
}

fn is_wav(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav"))
}

fn stem_tokens(path: &Path) -> Option<Vec<String>> {
    let stem = path.file_stem()?.to_str()?;
    Some(
        // Parentheses stay attached, so a copy tag like `(1)` is one non-part
        // token rather than the digit `1`.
        stem.split(|c: char| !c.is_alphanumeric() && c != '(' && c != ')')
            .filter(|token| !token.is_empty())
            .map(str::to_ascii_lowercase)
            .collect(),
    )
}

/// Programme audio: one clip per stem laid back-to-back from 0 until the
/// timeline ends. Each clip length is snapped to whole timeline frames before
/// the next stem is placed, so part boundaries stay frame-exact and match the
/// save-time clamp; the last clip is trimmed to the time left, stems past the
/// end are not pooled, and a short sequence warns with the last placed stem.
fn add_audio_track(
    project: &mut Project,
    timeline: &mut Timeline,
    next_clip: &mut u32,
    audio: &[PathBuf],
    fps: Seconds,
    notes: &mut Vec<String>,
) -> Result<()> {
    if audio.is_empty() {
        return Ok(());
    }
    let timeline_end = timeline.end();
    let track = timeline.add_track(TrackKind::Audio);
    let mut at = Seconds::from_integer(0);
    let mut last_label = String::from("MIC 1 audio");
    for path in audio {
        if at >= timeline_end {
            break;
        }
        let canonical = path
            .canonicalize()
            .with_context(|| format!("{} not found", path.display()))?;
        let report = probe(&canonical)?;
        let duration = report.duration();
        let remaining = timeline_end - at;
        let available = duration.map_or(remaining, |d| if d < remaining { d } else { remaining });
        let Some(len) = snap_to_frames(available, duration, remaining, fps) else {
            continue;
        };
        let (asset, _) = project.add_asset(canonical, report)?;
        timeline.tracks[track]
            .segments
            .push(Segment::Clip(Clip::new(
                take_clip(next_clip)?,
                asset,
                Seconds::from_integer(0),
                len,
            )));
        at = checked_add(&at, &len)
            .context("audio timeline offset overflows in the switcher log")?;
        last_label = path.file_name().map_or_else(
            || path.display().to_string(),
            |n| n.to_string_lossy().into_owned(),
        );
    }
    if at < timeline_end {
        notes.push(format!(
            "warning: {last_label} is shorter than the timeline; the tail is silent"
        ));
    }
    Ok(())
}

/// Snap a clip's length onto the frame grid with `clamp_to_media`'s rounding
/// (half away from zero), stepping one frame down when rounding up would run
/// past the media or the time left. `None` when not even one frame fits.
fn snap_to_frames(
    available: Seconds,
    media: Option<Seconds>,
    remaining: Seconds,
    fps: Seconds,
) -> Option<Seconds> {
    let frames = whole_frames(available, fps)?;
    let fits = |n: i64| {
        frames_to_seconds(n, fps)
            .is_some_and(|len| len <= remaining && media.is_none_or(|d| len <= d))
    };
    let frames = if fits(frames) { frames } else { frames - 1 };
    (frames > 0)
        .then(|| frames_to_seconds(frames, fps))
        .flatten()
}

fn push_clip(timeline: &mut Timeline, clip: Clip) {
    timeline.tracks[0].segments.push(Segment::Clip(clip));
}

fn record_graphic_gap(
    timeline: &mut Timeline,
    offset: &mut Seconds,
    duration: Seconds,
    label: &str,
    notes: &mut Vec<String>,
) -> Result<()> {
    push_gap(timeline, offset, duration)?;
    notes.push(format!(
        "warning: {label} imported as a gap (program graphics/stills are not clips)"
    ));
    Ok(())
}

fn advance_offset(offset: Seconds, delta: Seconds) -> Result<Seconds> {
    checked_add(&offset, &delta).context("timeline offset overflows in the switcher log")
}

fn push_gap(timeline: &mut Timeline, offset: &mut Seconds, duration: Seconds) -> Result<()> {
    if let Some(Segment::Gap(gap)) = timeline.tracks[0].segments.last_mut() {
        gap.duration = checked_add(&gap.duration, &duration)
            .context("gap duration overflows in the switcher log")?;
    } else {
        timeline.tracks[0]
            .segments
            .push(Segment::Gap(Gap { duration }));
    }
    *offset = advance_offset(*offset, duration)?;
    Ok(())
}

fn cut_is_camera(log: &Log, cut: &Cut) -> bool {
    log.sources
        .get(&cut.source)
        .and_then(|source| source.name.as_deref())
        .and_then(parse_cam)
        .is_some()
}

fn cut_name(log: &Log, cut: &Cut) -> String {
    log.sources
        .get(&cut.source)
        .and_then(|source| source.name.clone())
        .unwrap_or_else(|| format!("source {}", cut.source))
}

fn clip_for(
    next: &mut u32,
    asset: u32,
    start: i64,
    end: i64,
    session_start: i64,
    fps: Seconds,
) -> Result<Clip> {
    let id = take_clip(next)?;
    let rel = seconds_between(session_start, start, fps)?;
    let dur = seconds_between(start, end, fps)?;
    let out = checked_add(&rel, &dur).context("clip span overflows in the switcher log")?;
    Ok(Clip::new(id, asset, rel, out))
}

fn group_part(
    asset: u32,
    group_start: Seconds,
    start: i64,
    end: i64,
    session_start: i64,
    fps: Seconds,
) -> Result<MediaPart> {
    Ok(MediaPart {
        asset,
        group_start,
        file_start: seconds_between(session_start, start, fps)?,
        duration: seconds_between(start, end, fps)?,
    })
}

fn take_clip(next: &mut u32) -> Result<u32> {
    if *next == u32::MAX {
        bail!("clip id space exhausted");
    }
    let id = *next;
    *next += 1;
    Ok(id)
}

fn seconds_between(from: i64, to: i64, fps: Seconds) -> Result<Seconds> {
    let frames = to
        .checked_sub(from)
        .context("frame count overflow in the switcher log")?;
    frames_to_seconds(frames, fps).context("frame time is too large to represent")
}

fn parse_maps(raw: &[String]) -> Result<BTreeMap<String, PathBuf>> {
    let mut maps = BTreeMap::new();
    for entry in raw {
        let (name, path) = entry
            .split_once('=')
            .with_context(|| format!("--map expects NAME=PATH, got {entry:?}"))?;
        if name.trim().is_empty() || path.trim().is_empty() {
            bail!("--map expects NAME=PATH, got {entry:?}");
        }
        maps.insert(name.trim().to_string(), PathBuf::from(path.trim()));
    }
    Ok(maps)
}

#[allow(clippy::too_many_arguments)]
fn resolve_source(
    log: &Log,
    session: &Session,
    index: u32,
    show_dir: &Path,
    media: Option<&Path>,
    maps: &BTreeMap<String, PathBuf>,
    manifest: Option<&Value>,
    manifest_dir: Option<&Path>,
) -> Result<Resolved> {
    let source = log
        .sources
        .get(&index)
        .with_context(|| format!("source {index} is not declared in the log"))?;
    let name = source
        .name
        .clone()
        .unwrap_or_else(|| format!("source {index}"));
    let cam = parse_cam(&name).with_context(|| {
        format!("{name:?} is not a camera source; program graphics/stills are not imported")
    })?;
    let declared = session
        .files
        .get(&index)
        .or(source.file.as_ref())
        .with_context(|| format!("{name:?} has no file declared"))?;
    let mut candidates = Vec::new();
    if let Some(path) = maps.get(&name) {
        candidates.push(path.clone());
    }
    let declared_path = PathBuf::from(declared);
    if declared_path.is_absolute() {
        candidates.push(declared_path.clone());
        if let Some(dir) = media
            && let Some(base) = declared_path.file_name()
        {
            candidates.push(dir.join(base));
        }
    } else {
        candidates.push(show_dir.join(&declared_path));
        if let Some(dir) = media {
            candidates.push(dir.join(&declared_path));
            if let Some(base) = declared_path.file_name() {
                candidates.push(dir.join(base));
            }
        }
    }
    if let Some(iso) = manifest_iso_file(manifest, cam, session.part) {
        if iso.is_absolute() {
            candidates.push(iso);
        } else {
            if let Some(dir) = manifest_dir {
                candidates.push(dir.join(&iso));
            }
            candidates.push(show_dir.join(&iso));
            if let Some(dir) = media {
                candidates.push(dir.join(&iso));
            }
        }
    }
    let path = candidates
        .into_iter()
        .find(|p| p.exists())
        .with_context(|| {
            format!("media for {name:?} ({declared}) not found; pass --media or --map {name}=PATH")
        })?
        .canonicalize()
        .with_context(|| format!("resolving {name:?}"))?;
    Ok(Resolved { path, cam })
}

/// Keep an open tail within both the manifest part length and the camera's
/// own media duration, since the final clamp will shorten it either way. An
/// overflowing manifest tail stays unrepresentable so import refuses it.
fn shorter_frames(manifest: Option<i64>, media: Option<i64>, start: i64) -> Option<i64> {
    match (manifest, media) {
        (Some(manifest), Some(media)) if start.checked_add(manifest).is_some() => {
            Some(manifest.min(media))
        }
        (Some(manifest), _) => Some(manifest),
        (None, Some(media)) => Some(media),
        (None, None) => None,
    }
}

fn probe_cached(project: &mut Project, path: &Path) -> Result<u32> {
    if let Some(asset) = project.asset_by_path(path) {
        return Ok(asset.id);
    }
    let report = probe(path)?;
    let (id, _) = project.add_asset(path.to_path_buf(), report)?;
    Ok(id)
}

fn first_video_size(project: &Project, timeline: &Timeline) -> Option<(u32, u32)> {
    timeline.tracks[0]
        .segments
        .iter()
        .find_map(|segment| match segment {
            Segment::Clip(clip) => project.asset(clip.asset).and_then(|a| a.video_size()),
            Segment::Gap(_)
            | Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => None,
        })
        .or_else(|| project.media.iter().find_map(|a| a.video_size()))
}
