//! `nile import`, `nile import-edl` and `nile import-otio`: probe media into
//! the pool and rebuild a timeline from an EDL or an OTIO document.

use nle_store::prelude::*;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::str::FromStr;

use anyhow::{Context, Result, bail};

use nle_core::edit;
use nle_core::edl::{self, EdlEvent};
use nle_core::otio;
use nle_core::otio::OtioItem;
use nle_core::time::{parse_timecode, timecode_to_frames};
use nle_core::timeline::{Segment, Timeline, TrackKind};
use nle_core::{Document, Project, VideoSettings, frame_of};
use nle_ffmpeg::probe;

use super::detect::append_spans;
use super::project::secs_f64;
use super::{CommandReport, asset_summary};
use crate::say;
use crate::session::{WriteGuard, save_project_and_history_with_guard};

/// Guard, then load an existing project for `--append`, or prepare a fresh
/// one for `--force`/new. Shared by the EDL/OTIO/ATEM rebuilders so none can
/// overwrite a concurrent save during the probe/import.
pub(super) fn prepare_import(
    project_path: &Path,
    append: bool,
    force: bool,
) -> Result<(WriteGuard, Project)> {
    if append && force {
        bail!(
            "--append and --force are mutually exclusive: --append adds to the existing project, --force replaces it"
        );
    }
    let guard = WriteGuard::capture(project_path);
    let project = if append {
        Project::load(project_path).with_context(|| {
            format!(
                "--append needs an existing project at {}",
                project_path.display()
            )
        })?
    } else {
        // `symlink_metadata` sees a dangling or looping symlink that
        // `Path::exists()` follows and reports absent.
        if std::fs::symlink_metadata(project_path).is_ok() && !force {
            bail!(
                "{} already exists (use --force to overwrite, or --append)",
                project_path.display()
            );
        }
        Project::new()
    };
    Ok((guard, project))
}

pub(crate) fn cmd_import(
    project_path: &Path,
    files: &[PathBuf],
    group: Option<&str>,
) -> Result<()> {
    let mut guard = WriteGuard::capture(project_path);
    let project = Project::load(project_path)?;
    let histories = edit::Histories::load_project_or_empty(project_path)?;
    let mut doc = Document::with_histories(project, histories);
    let playhead = frame_of(doc.fps.as_ref(), secs_f64(&doc.playhead));
    let (files, mut errors) = expand_import_paths(files);
    for e in &errors {
        say!("· {e}");
    }
    if files.is_empty() && !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    // `Path` is arbitrary bytes on Unix, but `nile.json` stores asset paths
    // as UTF-8 strings: refuse the batch here, before probing, so a valid
    // sibling is not half-imported and no `✓` can precede a save that is
    // guaranteed to fail.
    validate_import_paths(&files)?;

    let mut fresh: Vec<(PathBuf, nle_core::media::RawProbe)> = Vec::new();
    for file in &files {
        // Dedup before probing: re-importing a directory must not spawn
        // ffprobe for every file already in the pool.
        if let Some(a) = doc.asset_by_path(file) {
            say!("· {} already imported (asset #{})", file.display(), a.id);
            continue;
        }
        match probe(file) {
            Ok(report) => fresh.push((file.clone(), report)),
            // One unreadable file must not abort the rest of the batch (the
            // TUI reports per file and imports the good ones the same way).
            Err(e) => {
                let msg = format!("importing {}: {e}", file.display());
                say!("· {msg}");
                errors.push(msg);
            }
        }
    }
    if fresh.is_empty() && !errors.is_empty() {
        bail!("{}", errors.join("; "));
    }
    if group.is_some() && !errors.is_empty() {
        bail!("cannot form a media group: {}", errors.join("; "));
    }
    let imported_paths: Vec<PathBuf> = fresh.iter().map(|(p, _)| p.clone()).collect();
    // One undo entry for the whole command: `nile undo` peels the batch.
    let (ids, group_id) = if let Some(name) = group {
        let (ids, group_id) = doc.add_assets_with_group(fresh, playhead, name, files.clone())?;
        (ids, Some(group_id))
    } else {
        (doc.add_assets(fresh, playhead)?, None)
    };
    for (id, path) in ids.iter().zip(&imported_paths) {
        let asset = doc.asset(*id).context("asset vanished")?;
        say!(
            "✓ asset #{id}  {}  {}",
            path.display(),
            asset_summary(asset)
        );
    }
    let added = ids.len();
    if added > 0 || group_id.is_some() {
        save_project_and_history_with_guard(&mut doc, project_path, &mut guard)?;
    }
    if let Some(id) = group_id {
        say!(
            "✓ media group #{id} {group_name}",
            group_name = group.unwrap_or("")
        );
    }
    let clip_count = |p: &Project| {
        p.timeline
            .tracks
            .iter()
            .flat_map(|t| t.segments.iter())
            .filter(|s| matches!(s, Segment::Clip(_)))
            .count()
    };
    say!(
        "· {} — {} assets, {} clip(s)",
        project_path.display(),
        doc.media.len(),
        clip_count(&doc)
    );
    Ok(())
}
/// A `--group NAME=FILE,FILE,…` spec. Parsed by clap, so a malformed flag
/// fails before any file is probed and an empty name or parts list cannot
/// exist downstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GroupSpec {
    pub name: String,
    pub parts: Vec<PathBuf>,
}

impl FromStr for GroupSpec {
    type Err = String;

    fn from_str(s: &str) -> std::result::Result<Self, Self::Err> {
        let (name, list) = s
            .split_once('=')
            .ok_or_else(|| format!("expected NAME=FILE,FILE,… (got {s:?})"))?;
        let name = name.trim();
        if name.is_empty() {
            return Err(format!("expected a group name before '=' (got {s:?})"));
        }
        let parts = list
            .split(',')
            .map(str::trim)
            .map(|part| {
                if part.is_empty() {
                    Err(format!("group {name:?} has an empty part (got {s:?})"))
                } else {
                    Ok(PathBuf::from(part))
                }
            })
            .collect::<std::result::Result<Vec<_>, _>>()?;
        if parts.len() < 2 {
            return Err(format!(
                "group {name:?} needs at least two parts (NAME=FILE,FILE)"
            ));
        }
        Ok(Self {
            name: name.to_string(),
            parts,
        })
    }
}

/// Parse the TUI's raw `--group` values with the same grammar the CLI's clap
/// parser enforces.
#[cfg(feature = "tui")]
pub(crate) fn parse_group_specs(raw: &[String]) -> Result<Vec<GroupSpec>> {
    raw.iter()
        .map(|spec| GroupSpec::from_str(spec).map_err(anyhow::Error::msg))
        .collect()
}

/// Locate one explicit group part: as given, then in the importer's media
/// directory, then by a unique pooled file name. Unlike the directory scan,
/// a group part is a promise — a miss is fatal, not a warning.
fn resolve_group_part(project: &Project, raw: &Path, dir: &Path) -> Result<PathBuf> {
    let raw = expand_tilde(raw);
    for candidate in [raw.clone(), dir.join(&raw)] {
        if candidate.is_file() {
            return candidate
                .canonicalize()
                .with_context(|| format!("reading {}", candidate.display()));
        }
    }
    if let Some(name) = raw.file_name() {
        let matches: Vec<&PathBuf> = project
            .media
            .iter()
            .filter(|asset| asset.path.file_name() == Some(name))
            .map(|asset| &asset.path)
            .collect();
        match matches.as_slice() {
            [one] => return Ok((*one).clone()),
            [] => {}
            many => bail!(
                "group part {} matches {} pooled files — give a path",
                raw.display(),
                many.len()
            ),
        }
    }
    bail!("group part {} not found", raw.display())
}

/// Probe and pool a resolved part if it is new.
fn pool_group_part(project: &mut Project, path: &Path) -> Result<()> {
    if project.asset_by_path(path).is_some() {
        return Ok(());
    }
    let report = probe(path).with_context(|| format!("probing {}", path.display()))?;
    project.add_asset(path.to_path_buf(), report)?;
    Ok(())
}

/// Turn pooled parts into one group through the model's constructor, so
/// `nile import --group` and the importers share one part layout.
fn add_group_parts(project: &mut Project, spec: &GroupSpec, paths: &[PathBuf]) -> Result<u32> {
    // `ProjectError::Group` carries the id and part index, so it is already
    // self-contained — no context to hide it behind (the TUI flattens errors
    // with `to_string`).
    let parts = project.group_parts(paths)?;
    Ok(project.add_group(&spec.name, parts)?)
}

/// Parse `--size WxH` into pixels. Both `x` and `×` are accepted; zero is
/// refused here rather than reaching the export graph as a division by zero.
pub(crate) fn parse_size_arg(s: &str) -> Result<(u32, u32)> {
    let split = s
        .split_once(['x', 'X'])
        .or_else(|| s.split_once('×'))
        .ok_or_else(|| anyhow::anyhow!("invalid --size {s:?} (expected WxH, e.g. 1280x720)"))?;
    let parse = |what: &str, value: &str| -> Result<u32> {
        value.trim().parse::<u32>().map_err(|_| {
            anyhow::anyhow!("invalid --size {s:?}: {what} {value:?} is not a positive integer")
        })
    };
    let (width, height) = (parse("width", split.0)?, parse("height", split.1)?);
    if width == 0 || height == 0 {
        bail!("--size must be non-zero (got {s:?})");
    }
    Ok((width, height))
}

/// Settle the sequence's output size before anything is written.
///
/// A fresh import takes `--size` first, then the first video asset's size. An
/// append keeps the loaded sequence's size and refuses a conflicting
/// `--size` (like `--fps`); it fills a missing size from `--size` or a video
/// asset. Either way the final size must be known: an audio-only import still
/// needs a canvas for export's black base, and writing a project that cannot
/// render is not a successful import.
pub(super) fn settle_video_size(
    project: &mut Project,
    append: bool,
    requested: Option<&str>,
    inferred: Option<(u32, u32)>,
) -> Result<()> {
    let requested = requested.map(parse_size_arg).transpose()?;
    if append && let Some(existing) = project.video.as_ref() {
        if let Some((width, height)) = requested
            && (existing.width, existing.height) != (width, height)
        {
            bail!(
                "--append keeps the project's {}x{}; --size {width}x{height} would rebuild the canvas",
                existing.width,
                existing.height
            );
        }
        return Ok(());
    }
    let Some((width, height)) = requested.or(inferred) else {
        bail!(
            "no video size known — pass --size WxH (an audio-only import still needs an export canvas)"
        );
    };
    project.video = Some(VideoSettings { width, height });
    Ok(())
}

/// Find an existing track of `kind` with the same mute state that no incoming
/// track has claimed yet.
fn matching_track(
    project: &Project,
    used: &HashSet<usize>,
    kind: TrackKind,
    muted: bool,
) -> Option<usize> {
    project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .find(|(i, t)| !used.contains(i) && t.kind == kind && t.muted == muted)
        .map(|(i, _)| i)
}

/// Add a built import to the existing sequence at its end.
///
/// Each incoming track keeps its kind **and mute state**: it reuses the first
/// unclaimed existing track with the same pair, otherwise a new track is
/// created with that mute flag. The first video track goes to `video_track`
/// when given, and a mute mismatch there is refused rather than silently
/// unmuting (or muting) the target. Every target is padded to the common
/// `start` with a gap (`append_spans` coalesces it with a leading gap), so
/// tracks stay aligned instead of starting at their own ends. Clip ids are
/// renumbered from the project's next free id: the builders number from 1,
/// which would collide with existing clips.
pub(super) fn append_timeline(
    project: &mut Project,
    mut incoming: Timeline,
    video_track: Option<usize>,
) -> Result<()> {
    let start = project.timeline.end();
    let mut next_id = project.next_clip_id().ok();
    for track in &mut incoming.tracks {
        for segment in &mut track.segments {
            match segment {
                Segment::Clip(clip) => clip.id = Project::take_clip_id(&mut next_id)?,
                Segment::Transition(tr) => tr.id = Project::take_clip_id(&mut next_id)?,
                Segment::Text(text) => text.id = Project::take_clip_id(&mut next_id)?,
                Segment::Adjustment(adjustment) => {
                    adjustment.id = Project::take_clip_id(&mut next_id)?
                }
                Segment::Sequence(nested) => nested.id = Project::take_clip_id(&mut next_id)?,
                Segment::Gap(_) => {}
            }
        }
    }

    // Validate an explicit target even when the incoming document has no
    // video material: a bad `--track` is a user error regardless.
    if let Some(n) = video_track {
        let i = super::cli_index(n, "--track").map_err(anyhow::Error::msg)?;
        let track = project
            .timeline
            .track(i)
            .with_context(|| format!("no track #{n}"))?;
        if track.kind != TrackKind::Video {
            bail!("track #{n} is not a video track");
        }
    }

    let mut used: HashSet<usize> = HashSet::new();
    let mut first_video = true;
    for track in incoming.tracks {
        // An audio-only EDL still carries the model's empty base video track;
        // there is no material to append from it.
        if track.segments.is_empty() {
            continue;
        }
        let target = if first_video && track.kind == TrackKind::Video {
            first_video = false;
            match video_track {
                Some(n) => {
                    let i = super::cli_index(n, "--track").map_err(anyhow::Error::msg)?;
                    let existing = project
                        .timeline
                        .track(i)
                        .with_context(|| format!("no track #{n}"))?;
                    if existing.muted != track.muted {
                        bail!(
                            "--track {n} is {} but the imported video track is {} — pick a track with the same mute state",
                            if existing.muted { "muted" } else { "unmuted" },
                            if track.muted { "muted" } else { "unmuted" }
                        );
                    }
                    i
                }
                None => matching_track(project, &used, track.kind, track.muted)
                    .unwrap_or_else(|| add_matching_track(project, track.kind, track.muted)),
            }
        } else {
            matching_track(project, &used, track.kind, track.muted)
                .unwrap_or_else(|| add_matching_track(project, track.kind, track.muted))
        };
        used.insert(target);
        append_spans(project, target, start, track.segments);
    }
    Ok(())
}

/// Append a new empty track with the incoming track's kind and mute flag.
fn add_matching_track(project: &mut Project, kind: TrackKind, muted: bool) -> usize {
    let i = project.timeline.add_track(kind);
    project.timeline.tracks[i].muted = muted;
    i
}

mod atem;
mod edl_import;
mod media;
mod otio_import;
#[cfg(test)]
mod tests;

// `import_edl_work`/`import_otio_work`/`match_asset` are consumed by the TUI
// and the unit tests; the headless binary does not call them directly.
pub(crate) use atem::{AtemImport, cmd_import_atem};
#[allow(unused_imports)]
pub(crate) use edl_import::{EdlImport, cmd_import_edl, import_edl_work};
#[allow(unused_imports)]
pub(crate) use media::{
    expand_import_paths, expand_tilde, match_asset, validate_import_path, validate_import_paths,
};
#[allow(unused_imports)]
pub(crate) use otio_import::{OtioImport, cmd_import_otio, import_otio_work};
