//! Project/session command dispatch split out of `main`.

use super::*;

/// Commands that must run before project resolution (or with no project).
pub(super) fn dispatch_pre_project(cli: &Cli, cwd: &std::path::Path) -> Result<bool> {
    if let Cmd::Default { file, unset } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("`nile default` takes the project as its FILE argument, not --project");
        }
        cmd_default(cwd, file.as_deref(), *unset)?;
        return Ok(true);
    }
    // `refuse-live-session` asks for the exact state directory; print it
    // before any project load (the path may not exist yet).
    if let Cmd::StatePath = &cli.command {
        let project = match cli.project.clone() {
            Some(project) => project,
            None => cmd::project::resolve_default_project(cwd)?,
        };
        say!("{}", nle_store::state::state_dir(&project).display());
        return Ok(true);
    }
    // A report belongs to the output file, not the project: read it without
    // requiring a project in the current directory.
    if let Cmd::Report { file, json } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("`nile report` reads the sidecar beside FILE; --project is not used");
        }
        cmd_report(file, *json)?;
        return Ok(true);
    }
    // The action catalog is pure metadata: no project is needed.
    if let Cmd::Action {
        action: ActionCmd::Catalog { json },
    } = &cli.command
    {
        cmd::action::cmd_catalog(*json)?;
        return Ok(true);
    }
    // The operator skill is bundled with the binary, not the project.
    if let Cmd::Skill { action } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("`nile skill` is bundled with the binary; --project is not used");
        }
        cmd::skill::cmd_skill(action)?;
        return Ok(true);
    }
    // The analyzer child has no project: it reads the packed sample paths the
    // parent put on its stdin, so dispatch before project resolution.
    if let Cmd::AnalysisAnalyzer { external_task } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("analysis-analyzer is an internal child command; --project is not used");
        }
        analysis::run_analyzer(external_task)?;
        return Ok(true);
    }
    // The pane monitor's relay is a child of the TUI and has no project.
    if let Cmd::KittyRelay {
        columns,
        rows,
        command,
    } = &cli.command
    {
        if cli.project.is_some() {
            anyhow::bail!("kitty-relay is an internal child command; --project is not used");
        }
        preview::kitty_relay::run(command, *columns, *rows)?;
        return Ok(true);
    }
    Ok(false)
}

pub(super) fn dispatch_session_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        #[cfg(feature = "tui")]
        Cmd::Edit {
            monitor_pane,
            no_stream,
            dump,
            dump_size,
            dump_keys,
        } => {
            cmd_edit(
                project,
                *dump,
                dump_size,
                dump_keys,
                *monitor_pane,
                *no_stream,
            )?;
            Ok(true)
        }
        Cmd::Edl { track, sequence } => {
            cmd_edl(project, *track, *sequence)?;
            Ok(true)
        }
        Cmd::Serve { stdio, no_lock } => {
            serve::cmd_serve(project, *stdio, *no_lock)?;
            Ok(true)
        }
        Cmd::Mcp => {
            mcp::cmd_mcp(project)?;
            Ok(true)
        }
        Cmd::Project { action } => {
            cmd::project::cmd_project(project, action)?;
            Ok(true)
        }
        Cmd::Sequence { action } => {
            cmd_sequence(project, action)?;
            Ok(true)
        }
        Cmd::Cache { action } => {
            cmd_cache(project, action)?;
            Ok(true)
        }
        Cmd::Media {
            action: MediaCmd::Ls,
        } => {
            cmd_media_ls(project)?;
            Ok(true)
        }
        Cmd::Group { action } => {
            cmd_group(project, action)?;
            Ok(true)
        }
        Cmd::Action { action } => {
            cmd::action::cmd_action(project, action)?;
            Ok(true)
        }
        Cmd::Annotation {
            action: AnnotationCmd::Ls { sequence },
        } => {
            cmd_annotation_ls(project, *sequence)?;
            Ok(true)
        }
        Cmd::Annotation {
            action:
                AnnotationCmd::Check {
                    report,
                    sequence,
                    id,
                    json,
                },
        } => {
            cmd_annotation_check(project, report, *sequence, id, *json)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn dispatch_project_data_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        Cmd::Init { force } => {
            cmd_init(project, *force)?;
            Ok(true)
        }
        Cmd::Import { files, group } => {
            cmd_import(project, files, group.as_deref())?;
            Ok(true)
        }
        Cmd::Add {
            file,
            track,
            at,
            in_point,
            out_point,
            linked,
        } => {
            cmd_add(
                project,
                file,
                *track,
                at.as_deref(),
                in_point.as_deref(),
                out_point.as_deref(),
                *linked,
            )?;
            Ok(true)
        }
        Cmd::Show {
            json,
            maps,
            sequence,
        } => {
            cmd_show(project, *json, *maps, *sequence)?;
            Ok(true)
        }
        Cmd::History {
            json,
            sequence,
            limit,
        } => {
            cmd_history(project, *json, *sequence, *limit)?;
            Ok(true)
        }
        Cmd::Seek { at } => {
            cmd_seek(project, at.as_deref())?;
            Ok(true)
        }
        Cmd::Track {
            action: TrackCmd::Ls,
        } => {
            cmd_track_ls(project)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn dispatch_analysis_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        Cmd::Analysis {
            action:
                AnalysisCmd::AnalyzeAudio {
                    asset,
                    start,
                    duration,
                    window,
                    sample_rate,
                    channels,
                    analyzer,
                },
        } => {
            cmd::analysis::cmd_analyze_audio(
                project,
                cmd::analysis::AnalyzeAudioArgs {
                    asset: *asset,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    window: window.as_deref(),
                    sample_rate: *sample_rate,
                    channels: *channels,
                    analyzer: analyzer.as_deref(),
                },
            )?;
            Ok(true)
        }
        Cmd::Analysis {
            action:
                AnalysisCmd::Detect {
                    asset,
                    start,
                    duration,
                    fps,
                    width,
                    height,
                    labels,
                    analyzer,
                    min_confidence,
                },
        } => {
            cmd::analysis::cmd_detect(
                project,
                cmd::analysis::DetectArgs {
                    asset: *asset,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    fps: fps.as_deref(),
                    width: *width,
                    height: *height,
                    labels,
                    analyzer: analyzer.as_deref(),
                    min_confidence: *min_confidence,
                },
            )?;
            Ok(true)
        }
        Cmd::Analysis {
            action: AnalysisCmd::Import { asset, file },
        } => {
            cmd::analysis::cmd_import(project, *asset, file)?;
            Ok(true)
        }
        Cmd::Analysis {
            action:
                AnalysisCmd::Analyze {
                    asset,
                    start,
                    duration,
                    fps,
                    width,
                    height,
                },
        } => {
            cmd::analysis::cmd_analyze(
                project,
                cmd::analysis::AnalyzeArgs {
                    asset: *asset,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    fps: fps.as_deref(),
                    width: *width,
                    height: *height,
                },
            )?;
            Ok(true)
        }
        Cmd::Intent { action } => {
            cmd::intent::cmd_intent(project, action)?;
            Ok(true)
        }
        Cmd::Transcript { action } => {
            cmd::transcript::cmd_transcript(project, action)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn dispatch_frame_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        Cmd::Frames {
            asset,
            file,
            clip,
            sequence,
            start,
            duration,
            fps,
            width,
            height,
            out,
            cache,
            refresh,
            manifest,
        } => {
            cmd::frames::cmd_frames(
                project,
                cmd::frames::FramesArgs {
                    asset: *asset,
                    file: file.as_deref(),
                    clip: *clip,
                    sequence: *sequence,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    fps: fps.as_deref(),
                    width: *width,
                    height: *height,
                    out: out.as_deref(),
                    cache: *cache,
                    refresh: *refresh,
                    manifest: manifest.as_deref(),
                },
            )?;
            Ok(true)
        }
        Cmd::Transcribe {
            asset,
            audio,
            audio_group,
            ranges,
            model,
            glossary,
            language,
            diarize,
            diarization_out,
            force,
        } => {
            let ranges = match ranges {
                Some(text) => nle_core::action::parse_time_ranges(text)
                    .map_err(|error| anyhow::anyhow!("{error}"))?,
                None => Vec::new(),
            };
            cmd::transcribe::cmd_transcribe(
                project,
                cmd::transcribe::TranscribeArgs {
                    asset: *asset,
                    audio: audio.clone(),
                    audio_group: *audio_group,
                    ranges,
                    model: model.clone(),
                    glossary: glossary.clone(),
                    language: language.clone(),
                    diarize: *diarize,
                    diarization_out: diarization_out.clone(),
                    force: *force,
                },
            )?;
            Ok(true)
        }
        Cmd::Sheet { .. } => {
            dispatch_sheet(project, &cli.command)?;
            Ok(true)
        }
        Cmd::Still {
            at,
            out,
            sequence,
            json,
        } => {
            cmd::still::cmd_still(
                project,
                cmd::still::StillArgs {
                    at,
                    out,
                    sequence: *sequence,
                    json: *json,
                },
            )?;
            Ok(true)
        }
        Cmd::Job { action } => {
            cmd::job::cmd_job(project, action)?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn dispatch_import_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        Cmd::ImportEdl {
            file,
            media,
            fps,
            src_offset,
            map,
            group,
            append,
            track,
            size,
            force,
        } => {
            cmd_import_edl(EdlImport {
                project,
                file,
                media,
                fps: fps.as_deref(),
                src_offset,
                maps: map,
                groups: group,
                append: *append,
                track: *track,
                size: size.as_deref(),
                force: *force,
            })?;
            Ok(true)
        }
        Cmd::ImportAtem {
            file,
            media,
            manifest,
            map,
            fps,
            audio,
            no_audio,
            append,
            track,
            size,
            force,
        } => {
            cmd_import_atem(AtemImport {
                project,
                file,
                media: media.as_deref(),
                manifest: manifest.as_deref(),
                maps: map,
                fps: fps.as_deref(),
                audio: audio.as_deref(),
                no_audio: *no_audio,
                append: *append,
                track: *track,
                size: size.as_deref(),
                force: *force,
            })?;
            Ok(true)
        }
        Cmd::ImportOtio {
            file,
            media,
            fps,
            remap,
            group,
            append,
            track,
            size,
            force,
        } => {
            cmd_import_otio(OtioImport {
                project,
                file,
                media: media.as_deref(),
                fps: fps.as_deref(),
                remaps: remap,
                groups: group,
                append: *append,
                track: *track,
                size: size.as_deref(),
                force: *force,
            })?;
            Ok(true)
        }
        Cmd::DetectEdits {
            file,
            threshold,
            min_shot,
            black_min,
            no_gaps,
            fps,
            video_only,
            list,
            append,
            track,
            force,
        } => {
            cmd_detect_edits(DetectArgs {
                project,
                file: file.as_path(),
                threshold: *threshold,
                min_shot: min_shot.as_str(),
                black_min: black_min.as_str(),
                no_gaps: *no_gaps,
                fps: fps.as_deref(),
                video_only: *video_only,
                list: *list,
                append: *append,
                track: *track,
                force: *force,
            })?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

pub(super) fn dispatch_export_commands(cli: &Cli, project: &std::path::Path) -> Result<bool> {
    match &cli.command {
        Cmd::ExportOtio {
            file,
            sequence,
            strict,
            bake_effects,
        } => {
            cmd_export_otio(project, file, *sequence, *strict, *bake_effects)?;
            Ok(true)
        }
        Cmd::Bench {
            runs,
            preset,
            parallel,
        } => {
            cmd::export::cmd_bench(project, *runs, *preset, *parallel)?;
            Ok(true)
        }
        Cmd::Export {
            output,
            preset,
            encoder,
            crf,
            encoder_preset,
            bitrate,
            parallel,
            gain_db,
            sequence,
        } => {
            let options = ExportOptions {
                preset: *preset,
                encoder: encoder.map(Into::into),
                crf: *crf,
                encoder_preset: encoder_preset.clone(),
                bitrate: bitrate.clone(),
                parallel: *parallel,
                use_cache: true,
                gain_db: *gain_db,
            };
            cmd_export(project, output, *sequence, &options)?;
            Ok(true)
        }
        Cmd::Probe { file, json } => {
            cmd_probe(file, *json)?;
            Ok(true)
        }
        Cmd::Trim {
            input,
            in_point,
            out_point,
            output,
            encoder,
            copy,
            crf,
            preset,
            bitrate,
        } => {
            cmd_trim(
                input,
                in_point,
                out_point,
                output,
                (*encoder).into(),
                *copy,
                *crf,
                preset,
                bitrate,
            )?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Dispatch `sheet`: parse `--cams` into 1-based ids and call the command.
fn dispatch_sheet(project: &std::path::Path, command: &Cmd) -> Result<()> {
    let Cmd::Sheet {
        asset,
        start,
        end,
        columns,
        width,
        height,
        cam,
        cams,
        timestamps,
        out,
    } = command
    else {
        unreachable!("sheet dispatch on a non-sheet command");
    };
    let only: Vec<u32> = cams
        .as_deref()
        .map(|value| {
            value
                .split(',')
                .map(|part| {
                    let cam = part
                        .trim()
                        .parse::<u32>()
                        .map_err(|_| anyhow::anyhow!("--cams expects whole camera numbers"))?;
                    if cam == 0 {
                        anyhow::bail!("--cams numbers are 1-based, got 0");
                    }
                    Ok(cam)
                })
                .collect::<Result<Vec<_>, anyhow::Error>>()
        })
        .transpose()?
        .unwrap_or_default();
    cmd::sheet::cmd_sheet(
        project,
        cmd::sheet::SheetArgs {
            asset: *asset,
            start: start.as_deref(),
            end: end.as_deref(),
            columns: *columns,
            width: *width,
            height: *height,
            cams: cam,
            only: &only,
            timestamps: *timestamps,
            out,
        },
    )
}
