//! `--bake-effects`: render effect-bearing spans so Resolve sees their pixels.
//!
//! Standard OTIO has no transform/effect schema Resolve imports. We render
//! each contiguous span that carries clip effects through nile's own export
//! graph (the same slice/composite path as proxy renders), then put one opaque
//! baked clip per span on a top video track. The original cuts remain beneath
//! it and effects are cleared on the export clone so the ordinary OTIO lossy
//! policy does not also warn/drop them.
//!
//! Renders go to a temporary directory and only publish after a strict
//! preflight and a successful core export; stale span files from a previous
//! bake disappear with the replaced directory. Publishing is transactional
//! across the media directory and the OTIO output: the previous media is
//! moved aside and restored if the OTIO write fails.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, bail};

use nle_core::timeline::{Clip, Gap, Segment, Timeline, Track, TrackKind, TransitionSource};
use nle_core::{
    MediaOrigins, OtioExportError, OtioExportOptions, Project, Seconds, export_otio_with_origins,
};
use nle_ffmpeg::{AudioCodec, Encoder, ExportSpec, export_quiet, probe};

/// A baked export clone plus the temporary/final media directories.
pub(super) struct Baked {
    /// The project to serialize; the active sequence is the requested one.
    pub(super) project: Project,
    /// Assets whose final media path is published only by
    /// [`Baked::publish_and_write`].
    pub(super) baked_assets: BTreeSet<u32>,
    temp_dir: Option<PathBuf>,
    final_dir: PathBuf,
    /// Previous final media directory moved aside until the output commits.
    backup_dir: Option<PathBuf>,
    /// Whether `final_dir` currently holds newly published media.
    published_dir: bool,
    /// True once output and media are committed; Drop then only sweeps temp.
    committed: bool,
}

impl Baked {
    fn new(
        project: Project,
        baked_assets: BTreeSet<u32>,
        temp_dir: Option<PathBuf>,
        final_dir: PathBuf,
    ) -> Self {
        Self {
            project,
            baked_assets,
            temp_dir,
            final_dir,
            backup_dir: None,
            published_dir: false,
            committed: false,
        }
    }

    /// Atomically publish the rendered media directory and the OTIO output.
    /// The previous media directory is moved aside first, the new media is
    /// published, the output is written atomically, and only then is the
    /// backup removed. Any failure restores the previous media directory.
    pub(super) fn publish_and_write(&mut self, output: &Path, bytes: &[u8]) -> Result<()> {
        self.backup_dir = move_media_to_backup(&self.final_dir)?;
        if let Some(temp) = self.temp_dir.as_ref() {
            if let Err(error) = std::fs::rename(temp, &self.final_dir) {
                self.rollback_publish();
                return Err(error).with_context(|| {
                    format!("publishing baked media {}", self.final_dir.display())
                });
            }
            self.temp_dir = None;
            self.published_dir = true;
        }
        if let Err(error) = super::write_atomic(output, bytes) {
            self.rollback_publish();
            return Err(error);
        }
        self.commit_publish();
        Ok(())
    }

    /// Remove newly published media and restore the previous directory.
    fn rollback_publish(&mut self) {
        if self.published_dir {
            if let Err(error) = std::fs::remove_dir_all(&self.final_dir)
                && error.kind() != std::io::ErrorKind::NotFound
            {
                crate::say_err!(
                    "warning: could not remove baked media {}: {error}",
                    self.final_dir.display()
                );
            }
            self.published_dir = false;
        }
        if let Some(backup) = self.backup_dir.take()
            && let Err(error) = std::fs::rename(&backup, &self.final_dir)
        {
            crate::say_err!(
                "warning: could not restore previous baked media {} from {}: {error}",
                self.final_dir.display(),
                backup.display()
            );
        }
    }

    /// Keep the committed media/output and discard the previous backup.
    fn commit_publish(&mut self) {
        self.committed = true;
        if let Some(backup) = self.backup_dir.take()
            && let Err(error) = std::fs::remove_dir_all(&backup)
            && error.kind() != std::io::ErrorKind::NotFound
        {
            crate::say_err!(
                "warning: could not remove previous baked media {}: {error}",
                backup.display()
            );
        }
    }
}

impl Drop for Baked {
    fn drop(&mut self) {
        if !self.committed {
            self.rollback_publish();
        }
        if let Some(temp) = self.temp_dir.take() {
            let _ = std::fs::remove_dir_all(temp);
        }
    }
}

/// Move an existing final media directory to a unique sibling backup.
fn move_media_to_backup(final_dir: &Path) -> Result<Option<PathBuf>> {
    if !final_dir.exists() {
        return Ok(None);
    }
    let parent = final_dir.parent().unwrap_or_else(|| Path::new("."));
    let name = final_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "otio-media".into());
    let seed = media_seed();
    for attempt in 0..100u32 {
        let backup = parent.join(format!(
            "{name}.bak-{}-{seed}-{attempt}",
            std::process::id()
        ));
        if backup.exists() {
            continue;
        }
        match std::fs::rename(final_dir, &backup) {
            Ok(()) => return Ok(Some(backup)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("backing up baked media {}", final_dir.display()));
            }
        }
    }
    bail!(
        "could not back up baked media directory {}",
        final_dir.display()
    )
}

/// Build a temporary clone of `project` with every effect-bearing video span
/// rendered to media beside `output` and placed on a top video track. The
/// selected sequence is made active in the clone (the project is never saved).
pub(super) fn bake_effect_spans(
    project: &Project,
    sequence: u32,
    output: &Path,
    base: &Path,
    strict: bool,
) -> Result<Baked> {
    if output == Path::new("-") {
        bail!("--bake-effects needs an output FILE (its rendered media lives beside it)");
    }
    let mut selected = project.clone();
    selected.select_sequence(sequence)?;
    let target = super::follow_symlinks(output);
    let parent = target
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent = std::path::absolute(parent)
        .with_context(|| format!("resolving output directory {}", parent.display()))?;
    let stem = target
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "timeline".into());
    let final_dir = parent.join(format!(".{stem}.otio-media"));
    let spans = effect_spans(&selected.timeline);
    if spans.is_empty() {
        return Ok(Baked::new(selected, BTreeSet::new(), None, final_dir));
    }

    // Refuse non-bakeable lossy features before rendering anything. Effects
    // are cleared here because they will be baked; everything else keeps the
    // same strict/default policy as the real export.
    let mut preflight = selected.clone();
    clear_effects(&mut preflight);
    if let Err(error) = export_otio_with_origins(
        &preflight,
        sequence,
        base,
        &OtioExportOptions { strict },
        &MediaOrigins::new(),
    ) && (strict || !matches!(error, OtioExportError::Lossy(_)))
    {
        return Err(error.into());
    }

    let temp_dir = TempMediaDir(Some(make_temp_media_dir(&parent, &stem)?));
    let mut baked_content = Vec::with_capacity(spans.len());
    for (index, (start, end)) in spans.iter().enumerate() {
        let timeline = Timeline {
            tracks: crate::proxy::slice_tracks(&selected, *start, *end)
                .with_context(|| format!("slicing effect span #{index} ({start:?}..{end:?})"))?,
        };
        let mut sub = selected.clone();
        sub.timeline = timeline;
        sub.playhead = Seconds::from_integer(0);
        sub.audio = Default::default();
        let rendered = temp_dir.path().join(format!("span-{index:03}.mp4"));
        let spec = ExportSpec {
            output: rendered.clone(),
            encoder: Encoder::Cpu,
            crf: 18,
            preset: "fast".into(),
            bitrate: "12M".into(),
            audio: AudioCodec::Aac,
            gain_db: None,
            // Input seeking keeps a long timeline slice from decoding every
            // camera file from zero; baked media is a deliverable, so keyed
            // passes still compile at 2x rather than preview quality.
            preview: false,
            seek: true,
        };
        export_quiet(&sub, &spec)
            .with_context(|| format!("baking effect span #{index} ({start:?}..{end:?})"))?;
        let report = probe(&rendered).with_context(|| format!("probing {}", rendered.display()))?;
        let final_path = final_dir.join(format!("span-{index:03}.mp4"));
        let (asset, _) = selected.add_asset(final_path, report)?;
        baked_content.push((*start, *end, asset));
    }

    // Effects are now pixels on the baked top track; clear them so the core
    // exporter does not report the same effects as lossy/dropped. Transitions
    // carry effects on their sides too.
    clear_effects(&mut selected);

    // Insert above every existing video track, even when audio sits between
    // video tracks in the model's stack.
    let insert_at = selected
        .timeline
        .tracks
        .iter()
        .rposition(|track| track.kind == TrackKind::Video)
        .map_or(selected.timeline.tracks.len(), |i| i + 1);
    selected
        .timeline
        .tracks
        .insert(insert_at, Track::new(TrackKind::Video));
    let mut next_clip = Some(selected.next_clip_id()?);
    let mut cursor = Seconds::from_integer(0);
    let mut baked_assets = BTreeSet::new();
    for (start, end, asset) in baked_content {
        if start > cursor {
            selected.timeline.tracks[insert_at]
                .segments
                .push(Segment::Gap(Gap {
                    duration: start - cursor,
                }));
        }
        let duration = end - start;
        let id = Project::take_clip_id(&mut next_clip)?;
        selected.timeline.tracks[insert_at]
            .segments
            .push(Segment::Clip(Clip::new(
                id,
                asset,
                Seconds::from_integer(0),
                duration,
            )));
        baked_assets.insert(asset);
        cursor = end;
    }
    Ok(Baked::new(
        selected,
        baked_assets,
        Some(temp_dir.into_path()),
        final_dir,
    ))
}

/// Owns the in-progress render directory so early `?` errors remove it too.
struct TempMediaDir(Option<PathBuf>);

impl TempMediaDir {
    fn path(&self) -> &Path {
        self.0.as_deref().expect("temp media dir is present")
    }

    fn into_path(mut self) -> PathBuf {
        self.0.take().expect("temp media dir is present")
    }
}

impl Drop for TempMediaDir {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_dir_all(path);
        }
    }
}

fn clear_effects(project: &mut Project) {
    for track in &mut project.timeline.tracks {
        for segment in &mut track.segments {
            match segment {
                Segment::Clip(clip) => clip.effects.clear(),
                Segment::Transition(transition) => {
                    for side in [&mut transition.a, &mut transition.b] {
                        if let TransitionSource::Clip { effects, .. } = side {
                            effects.clear();
                        }
                    }
                }
                Segment::Adjustment(adjustment) => adjustment.effects.clear(),
                Segment::Gap(_) | Segment::Text(_) | Segment::Sequence(_) => {}
            }
        }
    }
}

fn media_seed() -> u128 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn make_temp_media_dir(parent: &Path, stem: &str) -> Result<PathBuf> {
    let seed = media_seed();
    for attempt in 0..100u32 {
        let path = parent.join(format!(
            ".{stem}.otio-media.tmp-{}-{seed}-{attempt}",
            std::process::id()
        ));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => {
                return Err(error)
                    .with_context(|| format!("creating baked media dir {}", path.display()));
            }
        }
    }
    bail!("could not create a temporary baked media directory beside {stem}")
}

/// Contiguous timeline spans on video tracks whose clips/sides carry effects,
/// widened until every straddling transition is contained whole.
fn effect_spans(timeline: &Timeline) -> Vec<(Seconds, Seconds)> {
    let zero = Seconds::from_integer(0);
    let mut spans = Vec::new();
    let mut transitions = Vec::new();
    for track in timeline.video_tracks() {
        let mut cursor = zero;
        for segment in &track.segments {
            let duration = segment.duration();
            let end = cursor + duration;
            let has_effect = match segment {
                Segment::Clip(clip) => !clip.effects.is_empty(),
                Segment::Transition(transition) => {
                    transitions.push((cursor, end));
                    [&transition.a, &transition.b]
                        .into_iter()
                        .any(|side| match side {
                            TransitionSource::Clip { effects, .. } => !effects.is_empty(),
                            TransitionSource::Black => false,
                        })
                }
                Segment::Adjustment(adjustment) => !adjustment.effects.is_empty(),
                Segment::Gap(_) | Segment::Text(_) | Segment::Sequence(_) => false,
            };
            if has_effect && end > cursor {
                spans.push((cursor, end));
            }
            cursor = end;
        }
    }
    spans.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)));
    let mut merged = merge_spans(spans);
    loop {
        let mut grew = false;
        for span in &mut merged {
            for &(start, end) in &transitions {
                if start < span.1 && end > span.0 && (start < span.0 || end > span.1) {
                    span.0 = span.0.min(start);
                    span.1 = span.1.max(end);
                    grew = true;
                }
            }
        }
        merged = merge_spans(merged);
        if !grew {
            break;
        }
    }
    merged
}

fn merge_spans(spans: Vec<(Seconds, Seconds)>) -> Vec<(Seconds, Seconds)> {
    let mut merged: Vec<(Seconds, Seconds)> = Vec::new();
    for (start, end) in spans {
        match merged.last_mut() {
            Some(last) if start <= last.1 => last.1 = last.1.max(end),
            _ => merged.push((start, end)),
        }
    }
    merged
}
