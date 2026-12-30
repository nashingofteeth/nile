//! `nile import-otio`: rebuild a timeline from an OTIO document.

use super::*;

use super::super::project::save_and_reset_history;
use super::media::pool_media_dir;
use crate::parse_fps_arg;
use nle_core::time::checked_add;
use nle_core::{Actor, Anchor, AnnotationKind, Provenance};

/// Locate a clip's media, trying both the raw `file://` path Resolve keeps and
/// its percent-decoded spelling. Explicit remaps and direct existing files are
/// checked for every spelling before the pooled-basename fallback, so a pooled
/// raw `%XX` decoy cannot shadow an existing decoded file.
fn resolve_otio_clip_path(
    project: &Project,
    clip: &otio::OtioClip,
    remap: &HashMap<String, PathBuf>,
    base: &Path,
) -> Result<PathBuf> {
    let mut spellings = vec![&clip.raw_path];
    if clip.path != clip.raw_path {
        spellings.push(&clip.path);
    }
    for raw in &spellings {
        if let Some(new) = remap.get(&raw.to_string_lossy().into_owned()) {
            return Ok(new.clone());
        }
    }
    let mut candidates = Vec::with_capacity(spellings.len());
    for raw in &spellings {
        let candidate = if raw.is_absolute() {
            raw.to_path_buf()
        } else {
            base.join(raw)
        };
        if candidate.exists() {
            return Ok(candidate);
        }
        candidates.push(candidate);
    }
    for raw in &spellings {
        if let Some(name) = raw.file_name() {
            let needle = name.to_string_lossy();
            for asset in &project.media {
                if asset
                    .path
                    .file_name()
                    .map(|n| n.to_string_lossy() == needle)
                    .unwrap_or(false)
                {
                    return Ok(asset.path.clone());
                }
            }
        }
    }
    let shown = candidates
        .last()
        .or_else(|| candidates.first())
        .cloned()
        .unwrap_or_else(|| clip.path.clone());
    bail!(
        "{} not found (use --remap or --media to relocate it)",
        shown.display()
    )
}

type ClipKey = (PathBuf, PathBuf);

fn clip_key(c: &otio::OtioClip) -> ClipKey {
    (c.raw_path.clone(), c.path.clone())
}

/// Resolve, probe and pool every distinct clip spelling in the document.
fn resolve_otio_clips(
    project: &mut Project,
    doc: &otio::OtioDoc,
    remap: &HashMap<String, PathBuf>,
    base: &Path,
) -> Result<HashMap<ClipKey, u32>> {
    let mut by_clip: HashMap<ClipKey, u32> = HashMap::new();
    for track in &doc.tracks {
        for item in &track.items {
            let OtioItem::Clip(c) = item else { continue };
            let key = clip_key(c);
            if by_clip.contains_key(&key) {
                continue;
            }
            let located = resolve_otio_clip_path(project, c, remap, base)
                .with_context(|| format!("clip {:?}", c.name))?;
            let canonical = located
                .canonicalize()
                .with_context(|| format!("clip {:?}: {} not found", c.name, located.display()))?;
            // Append starts from a populated pool: reuse an asset already
            // there rather than re-probing (and possibly adding a second
            // entry for the same path).
            if let Some(asset) = project.asset_by_path(&canonical) {
                by_clip.insert(key, asset.id);
                continue;
            }
            let report = probe(&canonical)?;
            let (id, _) = project.add_asset(canonical, report)?;
            by_clip.insert(key, id);
        }
    }
    Ok(by_clip)
}

/// Arguments for [`cmd_import_otio`] and [`import_otio_work`].
pub(crate) struct OtioImport<'a> {
    pub project: &'a Path,
    pub file: &'a Path,
    pub media: Option<&'a Path>,
    pub fps: Option<&'a str>,
    pub remaps: &'a [String],
    pub groups: &'a [GroupSpec],
    pub append: bool,
    pub track: Option<usize>,
    pub size: Option<&'a str>,
    pub force: bool,
}

/// Add Stack point markers as open sequence annotations, shifted by `offset`
/// for `--append`.
fn add_imported_markers(
    project: &mut Project,
    markers: &[otio::OtioMarker],
    offset: nle_core::Seconds,
) -> Result<()> {
    let provenance = Provenance {
        actor: Actor::Human,
        at: crate::history_view::now_ms(),
    };
    let sequence = project.active_id();
    for marker in markers {
        let time = checked_add(&marker.time, &offset)
            .ok_or_else(|| anyhow::anyhow!("marker time overflow"))?;
        project
            .add_annotation(
                sequence,
                AnnotationKind::Marker {
                    text: marker.name.clone(),
                },
                Anchor::Sequence { time },
                provenance.clone(),
            )
            .with_context(|| format!("adding imported marker {:?}", marker.name))?;
    }
    Ok(())
}

pub(crate) fn cmd_import_otio(args: OtioImport<'_>) -> Result<()> {
    import_otio_work(args).map(|r| r.print())
}

/// The work behind `import-otio` (and the TUI's `:otio-import`).
pub(crate) fn import_otio_work(args: OtioImport<'_>) -> Result<CommandReport> {
    let OtioImport {
        project: project_path,
        file: otio_path,
        media: media_dir,
        fps: fps_arg,
        remaps,
        groups,
        append,
        track,
        size: size_arg,
        force,
    } = args;
    let (guard, mut project) = prepare_import(project_path, append, force)?;
    let text = std::fs::read_to_string(otio_path)
        .with_context(|| format!("reading {}", otio_path.display()))?;
    let doc = otio::parse(&text).with_context(|| format!("parsing {}", otio_path.display()))?;

    let mut scan_notes = Vec::new();
    if let Some(dir) = media_dir {
        let (_, notes) = pool_media_dir(&mut project, dir)?;
        scan_notes = notes;
    }

    let remap: HashMap<String, PathBuf> = remaps
        .iter()
        .map(|m| {
            let (old, new) = m
                .split_once('=')
                .ok_or_else(|| anyhow::anyhow!("--remap expects OLD=NEW, got {m:?}"))?;
            Ok((old.to_string(), PathBuf::from(new)))
        })
        .collect::<Result<_>>()?;
    let base = otio_path.parent().unwrap_or_else(|| Path::new("."));

    // Explicit groups pool their parts before clip resolution, so a group
    // part can satisfy a clip whose path moved (the pooled-name fallback),
    // exactly as the EDL importer does.
    for spec in groups {
        let mut paths = Vec::with_capacity(spec.parts.len());
        for raw in &spec.parts {
            let resolved = resolve_group_part(&project, raw, base)?;
            pool_group_part(&mut project, &resolved)?;
            paths.push(resolved);
        }
        add_group_parts(&mut project, spec, &paths)?;
    }

    // Resolve + probe every distinct clip spelling (raw and decoded paths can
    // differ even when the decoded spelling is shared).
    let by_clip = resolve_otio_clips(&mut project, &doc, &remap, base)?;

    let fps = match (append, project.fps, fps_arg) {
        // As with EDL append, the existing sequence's grid wins; a
        // conflicting `--fps` would quantize the same spans differently.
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
        (_, _, None) => doc.fps,
    };
    if project.fps.is_none() {
        project.fps = Some(fps);
    }
    let size = doc
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Video)
        .flat_map(|t| &t.items)
        .find_map(|item| match item {
            OtioItem::Clip(c) => by_clip
                .get(&clip_key(c))
                .and_then(|id| project.asset(*id))
                .and_then(|a| a.video_size()),
            OtioItem::Gap(_) | OtioItem::Transition(_) => None,
        });
    settle_video_size(&mut project, append, size_arg, size)?;

    let timeline = otio::build_resolved(&doc, &|c| by_clip.get(&clip_key(c)).copied())
        .with_context(|| format!("building timeline from {}", otio_path.display()))?;
    let marker_offset = if append {
        project.timeline.end()
    } else {
        nle_core::Seconds::from_integer(0)
    };
    if append {
        append_timeline(&mut project, timeline, track)?;
    } else {
        project.timeline = timeline;
    }
    add_imported_markers(&mut project, &doc.markers, marker_offset)?;
    // Keep every clip inside its media and on the frame grid.
    let clamp_notes = edit::clamp_project(&mut project);
    project.validate()?;
    save_and_reset_history(&project, project_path, Some(&guard))?;

    let mut report = CommandReport::new(String::new());
    report.warnings = scan_notes;
    for w in doc.warnings.iter().chain(clamp_notes.iter()) {
        report.warn(format!("warning: {w}"));
    }
    let clips = project
        .timeline
        .tracks
        .iter()
        .flat_map(|t| t.segments.iter())
        .filter(|s| matches!(s, Segment::Clip(_)))
        .count();
    let action = if append { "appended" } else { "imported" };
    report.summary = format!(
        "✓ {} — {} {} track(s), {} asset(s), {} clip(s)",
        project_path.display(),
        action,
        project.timeline.tracks.len(),
        project.media.len(),
        clips
    );
    Ok(report)
}
