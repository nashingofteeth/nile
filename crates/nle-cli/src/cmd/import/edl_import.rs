//! `nile import-edl`: rebuild a timeline from a CMX3600 EDL.

use super::*;

use super::super::project::save_and_reset_history;
use super::media::{match_asset, pool_media_dir};
use crate::parse_fps_arg;

/// Resolve an EDL event to an asset id: an explicit `--map` reel, then the
/// `SOURCE FILE`/`FROM CLIP NAME` filename, then the reel field.
pub(crate) fn resolve_reel(
    project: &Project,
    map: &HashMap<String, PathBuf>,
    ev: &EdlEvent,
) -> Option<u32> {
    if let Some(path) = map.get(&ev.reel)
        && let Some(a) = project.asset_by_path(path)
    {
        return Some(a.id);
    }
    for cand in [ev.source_file.as_deref(), ev.clip_name.as_deref()]
        .into_iter()
        .flatten()
    {
        if let Some(id) = match_asset(project, cand) {
            return Some(id);
        }
    }
    // A black reel is empty space, not a clip: the fuzzy edge rule would
    // latch `BL` onto `blue.mp4`. Only an explicit `--map` or a
    // `SOURCE FILE`/`FROM CLIP NAME` hint resolves it; `build` turns the
    // unresolved black reel into a gap.
    if edl::is_black_reel(&ev.reel) {
        return None;
    }
    match_asset(project, &ev.reel)
}

/// Arguments for [`cmd_import_edl`] and [`import_edl_work`]. A parameter
/// struct keeps the call sites readable and clippy's `too_many_arguments`
/// quiet — an options object instead of a long positional list.
pub(crate) struct EdlImport<'a> {
    pub project: &'a Path,
    pub file: &'a Path,
    pub media: &'a Path,
    pub fps: Option<&'a str>,
    pub src_offset: &'a str,
    pub maps: &'a [String],
    pub groups: &'a [GroupSpec],
    pub append: bool,
    pub track: Option<usize>,
    pub size: Option<&'a str>,
    pub force: bool,
}

pub(crate) fn cmd_import_edl(args: EdlImport<'_>) -> Result<()> {
    import_edl_work(args).map(|r| r.print())
}

/// The work behind `import-edl` (and the TUI's `:edl-import`).
pub(crate) fn import_edl_work(args: EdlImport<'_>) -> Result<CommandReport> {
    let EdlImport {
        project: project_path,
        file: edl_path,
        media: media_dir,
        fps: fps_arg,
        src_offset,
        maps,
        groups,
        append,
        track,
        size: size_arg,
        force,
    } = args;
    if append && force {
        bail!(
            "--append and --force are mutually exclusive: --append adds to the existing project, --force replaces it"
        );
    }
    let mut project = if append {
        Project::load(project_path).with_context(|| {
            format!(
                "--append needs an existing project at {}",
                project_path.display()
            )
        })?
    } else {
        if project_path.exists() && !force {
            bail!(
                "{} already exists (use --force to overwrite, or --append)",
                project_path.display()
            );
        }
        Project::new()
    };
    let text = std::fs::read_to_string(edl_path)
        .with_context(|| format!("reading {}", edl_path.display()))?;
    let doc = edl::parse(&text).with_context(|| format!("parsing {}", edl_path.display()))?;

    // Probe + pool every media file, deduped by path. `pool_media_dir`
    // validates the whole scan first (the pool is stored as UTF-8), so a bad
    // name refuses the import before any file is probed.
    let add = |project: &mut Project, p: &Path| -> Result<PathBuf> {
        let canonical = p
            .canonicalize()
            .with_context(|| format!("{} not found", p.display()))?;
        if project.asset_by_path(&canonical).is_none() {
            let report = probe(&canonical)?;
            project.add_asset(canonical.clone(), report)?;
        }
        Ok(canonical)
    };

    let (_, mut notes) = pool_media_dir(&mut project, media_dir)?;
    let mut map: HashMap<String, PathBuf> = HashMap::new();
    for m in maps {
        let (reel, path) = m
            .split_once('=')
            .ok_or_else(|| anyhow::anyhow!("--map expects REEL=PATH, got {m:?}"))?;
        let canonical = add(&mut project, Path::new(path))?;
        map.insert(reel.to_string(), canonical);
    }

    // Explicit groups are part of the ingest: pool their parts and create the
    // recording before the timeline is built, so `show --json --maps` can
    // resolve group time.
    for spec in groups {
        let mut paths = Vec::with_capacity(spec.parts.len());
        for raw in &spec.parts {
            let resolved = resolve_group_part(&project, raw, media_dir)?;
            pool_group_part(&mut project, &resolved)?;
            paths.push(resolved);
        }
        add_group_parts(&mut project, spec, &paths)?;
    }
    // A wrong `--media` directory is still an error, but explicit parts
    // (`--map`, `--group`) are pooled media in their own right.
    if project.media.is_empty() {
        bail!("no media files found in {}", media_dir.display());
    }

    // Prefer the first video event's asset for settings; fall back to any.
    let (fps, size) = {
        let first_asset = doc
            .events
            .iter()
            .filter(|e| edl::channel_has(&e.channel, 'V'))
            .find_map(|e| resolve_reel(&project, &map, e))
            .and_then(|id| project.asset(id));
        let infer = || {
            first_asset
                .and_then(|a| a.fps())
                .or_else(|| project.media.iter().find_map(|a| a.fps()))
                .ok_or_else(|| anyhow::anyhow!("no frame rate known — pass --fps"))
        };
        let fps = match (append, project.fps, fps_arg) {
            // An append build must land on the sequence's own grid: a
            // different rate silently bends every record timecode and the
            // appended block drifts off the frame grid.
            (true, Some(project_fps), Some(arg)) => {
                let requested = parse_fps_arg(arg)?;
                if requested != project_fps {
                    bail!(
                        "--append keeps the project's frame rate ({}/{}); --fps {arg:?} would rebuild the grid",
                        project_fps.numer(),
                        project_fps.denom()
                    );
                }
                project_fps
            }
            (true, Some(project_fps), None) => project_fps,
            (_, _, Some(arg)) => parse_fps_arg(arg)?,
            (_, _, None) => infer()?,
        };
        let size = first_asset
            .and_then(|a| a.video_size())
            .or_else(|| project.media.iter().find_map(|a| a.video_size()));
        (fps, size)
    };
    if project.fps.is_none() {
        project.fps = Some(fps);
    }
    settle_video_size(&mut project, append, size_arg, size)?;

    let offset_frames = timecode_to_frames(parse_timecode(src_offset)?, fps, doc.drop_frame)
        .with_context(|| {
            format!("--src-offset {src_offset:?} is too long to represent at this frame rate")
        })?;
    let timeline = edl::build(&doc, fps, offset_frames, &|ev| {
        resolve_reel(&project, &map, ev)
    })
    .with_context(|| format!("building timeline from {}", edl_path.display()))?;
    if append {
        append_timeline(&mut project, timeline, track)?;
    } else {
        project.timeline = timeline;
    }
    // A non-cut event (a dissolve, wipe, key) was imported as a cut: say so,
    // rather than silently dropping what the EDL asked for.
    for w in &doc.warnings {
        notes.push(format!("warning: {w}"));
    }
    // Keep every clip inside its media and on the frame grid: an EDL's source
    // out-point can run past the file, and the model must not disagree with
    // what export can render (see `edit::clamp_project`).
    for n in edit::clamp_project(&mut project) {
        notes.push(format!("warning: {n}"));
    }
    project.validate()?;
    save_and_reset_history(&project, project_path, None)?;
    let action = if append { "appended" } else { "imported" };
    let mut report = CommandReport::new(format!(
        "✓ {} — {} {} event(s) → {} track(s), {} asset(s)",
        project_path.display(),
        action,
        doc.events.len(),
        project.timeline.tracks.len(),
        project.media.len()
    ));
    report.warnings = notes;
    Ok(report)
}
