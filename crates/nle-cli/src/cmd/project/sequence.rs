//! Sequence, group, annotation and report commands.

use super::*;

use crate::session::WriteGuard;

pub(crate) fn cmd_sequence(project_path: &Path, action: &SequenceCmd) -> Result<()> {
    let mut guard = WriteGuard::capture(project_path);
    match action {
        SequenceCmd::Ls => {
            let project = Project::load(project_path)?;
            say!(
                "{} — {} sequence(s)",
                project_path.display(),
                project.sequences.len()
            );
            for sequence in project.sequences_by_name() {
                let mark = if sequence.id == project.active_id() {
                    "*"
                } else {
                    " "
                };
                let fps = sequence
                    .fps
                    .map(|fps| format!("{}/{} fps", fps.numer(), fps.denom()))
                    .unwrap_or_else(|| "no fps".into());
                let video = sequence
                    .video
                    .as_ref()
                    .map(|v| format!("{}×{}", v.width, v.height))
                    .unwrap_or_else(|| "no size".into());
                let clips: usize = sequence
                    .timeline
                    .tracks
                    .iter()
                    .flat_map(|track| track.segments.iter())
                    .filter(|seg| matches!(seg, Segment::Clip(_)))
                    .count();
                let audio = if sequence.audio.is_active() {
                    format!(" · audio {}", sequence.audio.summary())
                } else {
                    String::new()
                };
                let origin = match &sequence.origin {
                    nle_core::SequenceOrigin::Root => String::new(),
                    nle_core::SequenceOrigin::Derived { from, .. } => {
                        format!(" · from #{from}")
                    }
                };
                let edits = if sequence.manual_edits > 0 {
                    format!(" · {} manual edit(s)", sequence.manual_edits)
                } else {
                    String::new()
                };
                let fit = if sequence.fit == nle_core::Fit::Stretch {
                    String::new()
                } else {
                    format!(" · fit {}", sequence.fit.label())
                };
                let sound = if sequence.audio_source == AudioSource::Tracks {
                    " · sound tracks".to_string()
                } else {
                    String::new()
                };
                say!(
                    "{mark} #{:<2} {:<20} {fps:<12} {video:<11} {clips} clip(s) · preset {}{audio}{origin}{edits}{fit}{sound}",
                    sequence.id,
                    sequence.name,
                    sequence.export_preset.label()
                );
            }
            Ok(())
        }
        SequenceCmd::Add {
            name,
            width,
            height,
            canvas,
            fit,
            fps,
            preset,
        } => {
            let video = match canvas {
                Some(canvas) => Some(canvas.size()),
                None => match (width, height) {
                    (Some(width), Some(height)) => Some(VideoSettings {
                        width: *width,
                        height: *height,
                    }),
                    (None, None) => None,
                    _ => bail!("--width and --height go together"),
                },
            };
            let fps = fps.as_deref().map(parse_fps_arg).transpose()?;
            let mut doc = Document::new(Project::load(project_path)?);
            let id =
                doc.add_sequence_with_fit(name.clone(), fps, video, preset.map(Into::into), *fit)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!("✓ sequence #{id} {name} (not active — `nile sequence use {id}`)");
            Ok(())
        }
        SequenceCmd::Derive {
            from,
            name,
            size,
            canvas,
            fit,
            fps,
            preset,
        } => {
            let video = match canvas {
                Some(canvas) => Some(canvas.size()),
                None => size
                    .as_deref()
                    .map(parse_size_arg)
                    .transpose()?
                    .map(|(width, height)| VideoSettings { width, height }),
            };
            let fps = fps.as_deref().map(parse_fps_arg).transpose()?;
            let mut doc = Document::new(Project::load(project_path)?);
            let id = doc.derive_sequence_with_fit(
                *from,
                name.clone(),
                fps,
                video,
                preset.map(Into::into),
                *fit,
            )?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!(
                "✓ sequence #{id} {name} (derived from #{from}, not active — `nile sequence use {id}`)"
            );
            Ok(())
        }
        SequenceCmd::Fit { id, fit } => {
            let mut doc = Document::new(Project::load(project_path)?);
            let desc = doc.set_fit(*id, *fit)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::AudioSource { id, source } => {
            let mut doc = Document::new(Project::load(project_path)?);
            let desc = doc.set_audio_source(*id, *source)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::Preset {
            id,
            preset,
            inherit,
        } => {
            let mut doc = Document::new(Project::load(project_path)?);
            let desc = match preset {
                Some(preset) => doc.set_export_preset(*id, (*preset).into())?,
                None => {
                    debug_assert!(*inherit, "clap requires one of preset/inherit");
                    doc.inherit_export_preset(*id)?
                }
            };
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::Regenerate {
            id,
            force,
            preset,
            inherit,
        } => {
            let project = Project::load(project_path)?;
            let histories = edit::Histories::load_project_or_empty(project_path)?;
            guard.accept_history_migration(project_path);
            let mut doc = Document::with_histories(project, histories);
            let choice = match (preset, inherit) {
                (Some(preset), false) => Some(nle_core::PresetChoice::Pin((*preset).into())),
                (None, true) => Some(nle_core::PresetChoice::Inherit),
                (None, false) => None,
                (Some(_), true) => unreachable!("clap conflicts --preset with --inherit"),
            };
            let desc = doc.regenerate_sequence_with_preset(*id, *force, choice)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            crate::session::save_history_with_guard(&doc, project_path, &guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::Rename { id, name } => {
            let mut doc = Document::new(Project::load(project_path)?);
            let desc = doc.rename_sequence(*id, name.clone())?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::Rm { id } => {
            let project = Project::load(project_path)?;
            let histories = edit::Histories::load_project_or_empty(project_path)?;
            guard.accept_history_migration(project_path);
            let mut doc = Document::with_histories(project, histories);
            let desc = doc.remove_sequence(*id)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            crate::session::save_history_with_guard(&doc, project_path, &guard)?;
            say!("✓ {desc}");
            Ok(())
        }
        SequenceCmd::Use { id } => sequence_use(project_path, *id, &mut guard),
        SequenceCmd::Audio {
            normalize,
            fade_in,
            fade_out,
        } => {
            let project = Project::load(project_path)?;
            if normalize.is_none() && fade_in.is_none() && fade_out.is_none() {
                say!(
                    "#{} {} · audio {}",
                    project.active_id(),
                    project.active_sequence().name,
                    project.audio.summary()
                );
                return Ok(());
            }
            let mut audio = project.audio;
            if let Some(normalize) = normalize {
                audio.normalize = *normalize;
            }
            if let Some(fade_in) = fade_in {
                audio.fade_in = parse_time(fade_in)
                    .with_context(|| format!("invalid --fade-in {fade_in:?}"))?;
            }
            if let Some(fade_out) = fade_out {
                audio.fade_out = parse_time(fade_out)
                    .with_context(|| format!("invalid --fade-out {fade_out:?}"))?;
            }
            let histories = edit::Histories::load_project_or_empty(project_path)?;
            guard.accept_history_migration(project_path);
            let mut doc = Document::with_histories(project, histories);
            let playhead = frame_of(doc.fps.as_ref(), secs_f64(&doc.playhead));
            let desc = doc.set_audio(audio, playhead)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            crate::session::save_history_with_guard(&doc, project_path, &guard)?;
            say!("✓ {desc}");
            Ok(())
        }
    }
}

/// `nile group ls|rm` — logical media recordings.
/// `sequence use`: switch the stored cursor's sequence. Kept out of
/// `cmd_sequence` so the dispatch stays under the complexity ratchet.
fn sequence_use(project_path: &Path, id: u32, guard: &mut WriteGuard) -> Result<()> {
    let mut doc = Document::new(Project::load(project_path)?);
    doc.select_sequence(id)?;
    let name = doc.active_sequence().name.clone();
    crate::session::save_with_guard(&mut doc, project_path, guard)?;
    say!("✓ sequence #{id} {name} is active");
    Ok(())
}

pub(crate) fn cmd_group(project_path: &Path, action: &GroupCmd) -> Result<()> {
    let mut guard = WriteGuard::capture(project_path);
    match action {
        GroupCmd::Ls => {
            let project = Project::load(project_path)?;
            if project.groups.is_empty() {
                say!("no media groups — `nile import --group NAME FILES…`");
                return Ok(());
            }
            say!(
                "{} — {} media group(s)",
                project_path.display(),
                project.groups.len()
            );
            for group in &project.groups {
                let end = group
                    .end()
                    .map(|end| format_seconds(&end))
                    .unwrap_or_else(|| "?".into());
                say!(
                    "  #{:<3} {:<20} {} part(s) · 0–{} s",
                    group.id,
                    group.name,
                    group.parts.len(),
                    end
                );
            }
            Ok(())
        }
        GroupCmd::Rm { id } => {
            let project = Project::load(project_path)?;
            let histories = edit::Histories::load_project_or_empty(project_path)?;
            guard.accept_history_migration(project_path);
            let mut doc = Document::with_histories(project, histories);
            let playhead = frame_of(doc.fps.as_ref(), secs_f64(&doc.playhead));
            let desc = doc.remove_group(*id, playhead)?;
            crate::session::save_with_guard(&mut doc, project_path, &mut guard)?;
            crate::session::save_history_with_guard(&doc, project_path, &guard)?;
            say!("✓ {desc}");
            Ok(())
        }
    }
}

/// How one annotation's anchor reads in a listing (shared with the TUI).
pub(crate) fn annotation_anchor_label(
    project: &Project,
    annotation: &nle_core::Annotation,
) -> String {
    match &annotation.anchor {
        nle_core::Anchor::Source { source, time } => match source {
            nle_core::SourceRef::Asset { id } => {
                format!("asset #{id} @ {} s", format_seconds(time))
            }
            nle_core::SourceRef::Group { id } => {
                format!("group #{id} @ {} s", format_seconds(time))
            }
        },
        nle_core::Anchor::Sequence { time } => {
            format!("sequence {} s", format_seconds(time))
        }
        nle_core::Anchor::Timeline { .. } => match project.annotation_span(annotation) {
            Some((start, end)) if start == end => {
                format!("timeline {} s", format_seconds(&start))
            }
            Some((start, end)) => format!(
                "timeline {}–{} s",
                format_seconds(&start),
                format_seconds(&end)
            ),
            None => "timeline (unresolved)".to_string(),
        },
    }
}

/// `nile report FILE [--json]` — the sidecar written beside an export.
pub(crate) fn cmd_report(file: &Path, json: bool) -> Result<()> {
    let sidecar = crate::cmd::check::report_sidecar(file);
    let report = nle_core::RenderReport::load(&sidecar)?;
    if json {
        say!("{}", serde_json::to_string_pretty(&report)?);
    } else {
        say!("{}", report.summary(&sidecar));
    }
    Ok(())
}

/// `nile annotation ls [--sequence ID]` — notes and markers, newest id last.
pub(crate) fn cmd_annotation_ls(project_path: &Path, sequence: Option<u32>) -> Result<()> {
    let project = Project::load(project_path)?;
    let sequence = sequence.unwrap_or(project.active_id());
    project
        .sequence(sequence)
        .ok_or(nle_core::ProjectError::SequenceNotFound(sequence))?;
    let annotations: Vec<&nle_core::Annotation> = project
        .annotations
        .iter()
        .filter(|a| a.sequence == sequence)
        .collect();
    if annotations.is_empty() {
        say!("no annotations on sequence #{sequence} — `nile annotation add TEXT`");
        return Ok(());
    }
    say!(
        "{} — {} annotation(s) on sequence #{sequence}",
        project_path.display(),
        annotations.len()
    );
    for annotation in annotations {
        let anchor = annotation_anchor_label(&project, annotation);
        let status = match annotation.status {
            nle_core::AnnotationStatus::Open => "open",
            nle_core::AnnotationStatus::Resolved => "resolved",
        };
        match &annotation.kind {
            nle_core::AnnotationKind::Note { text } => say!(
                "  #{:<3} [{status}] {:<6} {anchor} — {text:?}",
                annotation.id,
                "note"
            ),
            nle_core::AnnotationKind::Marker { text } => match text {
                Some(text) => say!(
                    "  #{:<3} [{status}] {:<6} {anchor} — {text:?}",
                    annotation.id,
                    "marker"
                ),
                None => say!(
                    "  #{:<3} [{status}] {:<6} {anchor}",
                    annotation.id,
                    "marker"
                ),
            },
            nle_core::AnnotationKind::Expectation { expect } => say!(
                "  #{:<3} [{status}] {:<6} {anchor} — {}",
                annotation.id,
                "expect",
                expect.name()
            ),
        }
    }
    Ok(())
}
