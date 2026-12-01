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

use nle_core::time::frames_to_seconds;
use nle_core::timeline::{Clip, Gap, Segment, Timeline, TrackKind};
use nle_core::{MediaPart, Project, Seconds};
use nle_ffmpeg::probe;

use super::super::project::save_and_reset_history;
use super::{CommandReport, append_timeline, settle_video_size};
use crate::parse_fps_arg;

mod log;
use log::{Log, Session, parse_cam, parse_log};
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
    pub append: bool,
    pub track: Option<usize>,
    pub size: Option<&'a str>,
    pub force: bool,
}

pub(crate) fn cmd_import_atem(args: AtemImport<'_>) -> Result<()> {
    import_atem_work(args).map(|r| r.print())
}

fn import_atem_work(args: AtemImport<'_>) -> Result<CommandReport> {
    if args.append && args.force {
        bail!("--append and --force are mutually exclusive");
    }
    if args.track.is_some() && !args.append {
        bail!("--track needs --append");
    }
    let mut project = if args.append {
        Project::load(args.project).with_context(|| {
            format!(
                "--append needs an existing project at {}",
                args.project.display()
            )
        })?
    } else {
        if args.project.exists() && !args.force {
            bail!(
                "{} already exists (use --force to overwrite, or --append)",
                args.project.display()
            );
        }
        Project::new()
    };
    let text = std::fs::read_to_string(args.file)
        .with_context(|| format!("reading {}", args.file.display()))?;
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

    let fps = match (args.fps, project.fps, manifest.as_ref()) {
        (Some(arg), _, _) => parse_fps_arg(arg)?,
        (None, Some(project_fps), _) if args.append => project_fps,
        (None, _, Some(manifest)) => manifest_fps(manifest)?,
        (None, Some(project_fps), None) => project_fps,
        (None, None, None) => bail!("no frame rate known — pass --fps"),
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

    for session in &log.sessions {
        let mut offset = timeline_start;
        let cuts = &session.cuts;
        for (i, cut) in cuts.iter().enumerate() {
            let start = cut.frames;
            let end = cuts.get(i + 1).map_or(session.end, |c| Some(c.frames));
            let Some(end) = end else {
                if !cut_is_camera(&log, cut) {
                    let end = session.end.unwrap_or(start);
                    if end > start {
                        push_gap(&mut timeline, seconds_between(start, end, fps)?);
                        notes.push(format!(
                            "warning: {} imported as a gap (program graphics/stills are not clips)",
                            cut_name(&log, cut)
                        ));
                        offset += seconds_between(start, end, fps)?;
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
                let part_frames = manifest_part_frames(manifest.as_ref(), session.part, fps)
                    .or_else(|| {
                        project.asset(asset).and_then(|a| a.duration()).map(|d| {
                            (nle_core::secs_f64(&d) * nle_core::secs_f64(&fps)).round() as i64
                        })
                    });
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
                offset += seconds_between(start, fallback, fps)?;
                continue;
            };
            if end <= start {
                continue;
            }
            if !cut_is_camera(&log, cut) {
                push_gap(&mut timeline, seconds_between(start, end, fps)?);
                notes.push(format!(
                    "warning: {} imported as a gap (program graphics/stills are not clips)",
                    cut_name(&log, cut)
                ));
                offset += seconds_between(start, end, fps)?;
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
            offset += seconds_between(start, end, fps)?;
        }
        timeline_start = offset;
    }
    if timeline.tracks[0].segments.is_empty() {
        bail!("switcher log produced no video cuts");
    }

    // Optional programme audio: one clip from 0 to the timeline end (or the
    // file's own length, whichever is shorter).
    if let Some(audio) = args.audio {
        let canonical = audio
            .canonicalize()
            .with_context(|| format!("{} not found", audio.display()))?;
        let report = probe(&canonical)?;
        let (asset, _) = project.add_asset(canonical, report)?;
        let duration = project.asset(asset).and_then(|a| a.duration());
        let end = timeline.end();
        let end = duration.map_or(end, |d| if d < end { d } else { end });
        let track = timeline.add_track(TrackKind::Audio);
        timeline.tracks[track]
            .segments
            .push(Segment::Clip(Clip::new(
                take_clip(&mut next_clip)?,
                asset,
                Seconds::from_integer(0),
                end,
            )));
        if duration.is_some_and(|d| d < timeline.end()) {
            notes.push("warning: --audio is shorter than the timeline; the tail is silent".into());
        }
    }
    let inferred = first_video_size(&project, &timeline);
    settle_video_size(&mut project, args.append, args.size, inferred)?;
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

    // One group per camera, with its parts in show order. A group whose parts
    // share one asset would overlap inside that file; skip it with a notice
    // instead of refusing an otherwise good import.
    for (cam, mut parts) in groups {
        parts.sort_by_key(|p| p.group_start);
        for part in &mut parts {
            part.group_start = append_offset + part.group_start;
        }
        if let Err(error) = project.add_group(format!("CAM {cam}"), parts) {
            notes.push(format!("warning: CAM {cam} media group skipped: {error}"));
        }
    }

    for n in nle_core::edit::clamp_project(&mut project) {
        notes.push(format!("warning: {n}"));
    }
    project.validate()?;
    save_and_reset_history(&project, args.project)?;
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

fn push_clip(timeline: &mut Timeline, clip: Clip) {
    timeline.tracks[0].segments.push(Segment::Clip(clip));
}

fn push_gap(timeline: &mut Timeline, duration: Seconds) {
    if let Some(Segment::Gap(gap)) = timeline.tracks[0].segments.last_mut() {
        gap.duration += duration;
    } else {
        timeline.tracks[0]
            .segments
            .push(Segment::Gap(Gap { duration }));
    }
}

fn cut_is_camera(log: &Log, cut: &log::Cut) -> bool {
    log.sources
        .get(&cut.source)
        .and_then(|source| source.name.as_deref())
        .and_then(parse_cam)
        .is_some()
}

fn cut_name(log: &Log, cut: &log::Cut) -> String {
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
    Ok(Clip::new(id, asset, rel, rel + dur))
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

fn manifest_fps(manifest: &Value) -> Result<Seconds> {
    let raw = manifest
        .get("timelineFps")
        .with_context(|| "manifest has no timelineFps — pass --fps")?;
    let text = match raw {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => bail!("manifest timelineFps is not a number"),
    };
    parse_fps_arg(&text)
}

fn manifest_part_frames(manifest: Option<&Value>, part: u32, fps: Seconds) -> Option<i64> {
    let manifest = manifest?;
    let seconds = manifest
        .get("isos")?
        .as_array()?
        .iter()
        .find(|iso| iso.get("part").and_then(Value::as_u64) == Some(part as u64))
        .and_then(|iso| iso.get("duration"))
        .or_else(|| {
            manifest
                .get("program")?
                .get("parts")?
                .as_array()?
                .iter()
                .find(|p| p.get("part").and_then(Value::as_u64) == Some(part as u64))
                .and_then(|p| p.get("duration"))
        })
        .or_else(|| {
            (part == 1)
                .then(|| manifest.get("program")?.get("duration"))
                .flatten()
        })?;
    let text = match seconds {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => return None,
    };
    let seconds: f64 = text.parse().ok()?;
    Some((seconds * nle_core::secs_f64(&fps)).round() as i64)
}

fn manifest_file(manifest: Option<&Value>, cam: u32, part: u32) -> Option<PathBuf> {
    let isos = manifest?.get("isos")?.as_array()?;
    isos.iter()
        .find(|iso| {
            iso.get("cam").and_then(Value::as_u64) == Some(cam as u64)
                && iso
                    .get("part")
                    .and_then(Value::as_u64)
                    .map_or(part == 1, |p| p == part as u64)
        })
        .and_then(|iso| iso.get("file"))
        .and_then(Value::as_str)
        .map(PathBuf::from)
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
    } else {
        candidates.push(show_dir.join(&declared_path));
        if let Some(dir) = media {
            candidates.push(dir.join(&declared_path));
            if let Some(base) = declared_path.file_name() {
                candidates.push(dir.join(base));
            }
        }
    }
    if let Some(iso) = manifest_file(manifest, cam, session.part) {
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
            Segment::Gap(_) | Segment::Transition(_) => None,
        })
        .or_else(|| project.media.iter().find_map(|a| a.video_size()))
}
