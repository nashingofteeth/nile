//! nile (alias nle) — a terminal-native NLE.
//!
//! M2 status: interactive editor — TUI dashboard, mpv monitor, vim keys,
//! instant EDL preview. Project file, media pool, timeline, and export
//! landed in M0/M1.

mod log;
#[cfg(feature = "tui")]
mod mpv;
mod preview;
mod proxy;
#[cfg(feature = "tui")]
mod rex;
// Keyframe timestamps back the pool's J/K keys; `cache prune` uses
// `cache_prune`, so the module itself is TUI-only.
#[cfg(feature = "tui")]
mod keyframes;
#[cfg(feature = "tui")]
mod tui;
// Timeline filmstrips back the video rows; `cache prune` uses `cache_prune`.
#[cfg(feature = "tui")]
mod filmstrip;
// Asset thumbnails back the pool preview; `cache prune` uses `cache_prune`.
#[cfg(feature = "tui")]
mod thumbnails;
// Waveform peaks back the timeline's audio row; `cache prune` uses
// `cache_prune`.
#[cfg(feature = "tui")]
mod waveform;
// The analysis sidecar host and the hidden analyzer child.
mod analysis;

// `say!`/`say_err!` are imported by path via `pub(crate) use`; order is irrelevant.
mod cache_prune;
mod cmd;
mod history_view;
mod jobs;
mod mcp;
mod serve;
mod session;

mod cli;

/// Print a line, tolerating a closed consumer (`nile show | head`). Rust
/// ignores `SIGPIPE`, so `say!` *panics* on the broken pipe; a Unix
/// tool should just stop talking. Same syntax as `say!` — all CLI
/// output goes through here. (A genuine write failure, e.g. a full disk,
/// is swallowed too: the exit status stays the command's, not the
/// terminal's.)
macro_rules! say {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stdout(), $($arg)*);
    }};
}
pub(crate) use say;

/// `say!` for warnings (stderr).
macro_rules! say_err {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}
pub(crate) use say_err;

pub(crate) use cli::{
    ActionCmd, AnalysisCmd, AnnotationCmd, CacheCmd, Cli, Cmd, GroupCmd, IntentCmd, JobCmd,
    MediaCmd, SequenceCmd, TrackCmd,
};

#[cfg(test)]
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
#[cfg(test)]
use clap::Parser;
use nle_core::edit;
use nle_core::{Action, Seconds, Target, parse_rate};
#[cfg(feature = "tui")]
use nle_ffmpeg::Encoder;
#[cfg(test)]
use nle_ffmpeg::RawProbe;

use cmd::check::cmd_annotation_check;
use cmd::detect::{DetectArgs, cmd_detect_edits};
use cmd::export::{ExportOptions, cmd_export};
use cmd::export_otio::cmd_export_otio;
use cmd::history::cmd_history;
use cmd::import::{
    AtemImport, EdlImport, OtioImport, cmd_import, cmd_import_atem, cmd_import_edl, cmd_import_otio,
};
use cmd::media::{cmd_probe, cmd_trim};
#[cfg(feature = "tui")]
use cmd::project::cmd_edit;
use cmd::project::{
    cmd_add, cmd_annotation_ls, cmd_cache, cmd_default, cmd_edl, cmd_group, cmd_init, cmd_media_ls,
    cmd_report, cmd_seek, cmd_sequence, cmd_show, cmd_track_ls,
};
use cmd::{cli_index, run_cli_action};

// ------------------------------------------------------------ action mapping

/// The user-facing text for a model error. Track numbers are 1-based in
/// the CLI and the TUI (`v1`, `a1`), so the model's 0-based index is
/// translated here — one place, so the two front-ends agree.
pub(crate) fn edit_message(e: &edit::EditError) -> String {
    match e {
        edit::EditError::TrackNotFound(n) => format!("no track #{}", n + 1),
        other => other.to_string(),
    }
}

/// Parse argv with the schema-aware long version (clap's derive `version`
/// only knows the package version).
fn parse_cli(argv: Vec<std::ffi::OsString>) -> Cli {
    use clap::{CommandFactory, FromArgMatches};
    // `long_version` needs a `'static` string; leak the one built at startup.
    let long: &'static str = Box::leak(cli::long_version().into_boxed_str());
    let command = Cli::command().long_version(long);
    let matches = command.get_matches_from(argv);
    Cli::from_arg_matches(&matches).unwrap_or_else(|error| error.exit())
}

fn main() -> Result<()> {
    let argv: Vec<std::ffi::OsString> = std::env::args_os().collect();
    let cli = parse_cli(argv.clone());
    let cwd = std::env::current_dir()?;
    if let Cmd::Default { file, unset } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("`nile default` takes the project as its FILE argument, not --project");
        }
        return cmd_default(&cwd, file.as_deref(), *unset);
    }
    // `refuse-live-session` asks for the exact state directory; print it
    // before any project load (the path may not exist yet).
    if let Cmd::StatePath = &cli.command {
        let project = match cli.project.clone() {
            Some(project) => project,
            None => cmd::project::resolve_default_project(&cwd)?,
        };
        say!("{}", nle_core::state::state_dir(&project).display());
        return Ok(());
    }
    // A report belongs to the output file, not the project: read it without
    // requiring a project in the current directory.
    if let Cmd::Report { file, json } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("`nile report` reads the sidecar beside FILE; --project is not used");
        }
        return cmd_report(file, *json);
    }
    // The action catalog is pure metadata: no project is needed.
    if let Cmd::Action {
        action: ActionCmd::Catalog { json },
    } = &cli.command
    {
        return cmd::action::cmd_catalog(*json);
    }
    // The analyzer child has no project: it reads the packed sample paths the
    // parent put on its stdin, so dispatch before project resolution.
    if let Cmd::AnalysisAnalyzer { external_task } = &cli.command {
        if cli.project.is_some() {
            anyhow::bail!("analysis-analyzer is an internal child command; --project is not used");
        }
        return analysis::run_analyzer(external_task).map_err(Into::into);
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
        return preview::kitty_relay::run(command, *columns, *rows).map_err(Into::into);
    }
    let project = match cli.project.clone() {
        Some(project) => project,
        None => cmd::project::resolve_default_project(&cwd)?,
    };
    // Process-bound commands and queries dispatch here; every edit-shaped
    // command falls through to the action catalog below — the same
    // executor (and undo history) the TUI uses.
    match &cli.command {
        #[cfg(feature = "tui")]
        Cmd::Edit {
            monitor_pane,
            no_stream,
            dump,
            dump_size,
            dump_keys,
        } => {
            return cmd_edit(
                &project,
                *dump,
                dump_size,
                dump_keys,
                *monitor_pane,
                *no_stream,
            );
        }
        Cmd::Edl { track, sequence } => return cmd_edl(&project, *track, *sequence),
        Cmd::Serve { stdio, no_lock } => return serve::cmd_serve(&project, *stdio, *no_lock),
        Cmd::Mcp => return mcp::cmd_mcp(&project),
        Cmd::Project { action } => return cmd::project::cmd_project(&project, action),
        Cmd::Init { force } => return cmd_init(&project, *force),
        Cmd::Import { files, group } => return cmd_import(&project, files, group.as_deref()),
        Cmd::Add {
            file,
            track,
            at,
            in_point,
            out_point,
        } => {
            return cmd_add(
                &project,
                file,
                *track,
                at.as_deref(),
                in_point.as_deref(),
                out_point.as_deref(),
            );
        }
        Cmd::Show {
            json,
            maps,
            sequence,
        } => return cmd_show(&project, *json, *maps, *sequence),
        Cmd::History {
            json,
            sequence,
            limit,
        } => return cmd_history(&project, *json, *sequence, *limit),
        Cmd::Seek { at } => return cmd_seek(&project, at.as_deref()),
        Cmd::Track {
            action: TrackCmd::Ls,
        } => return cmd_track_ls(&project),
        Cmd::Sequence { action } => return cmd_sequence(&project, action),
        Cmd::Cache { action } => return cmd_cache(&project, action),
        Cmd::Media {
            action: MediaCmd::Ls,
        } => return cmd_media_ls(&project),
        Cmd::Group { action } => return cmd_group(&project, action),
        Cmd::Action { action } => return cmd::action::cmd_action(&project, action),
        Cmd::Annotation {
            action: AnnotationCmd::Ls { sequence },
        } => return cmd_annotation_ls(&project, *sequence),
        Cmd::Annotation {
            action:
                AnnotationCmd::Check {
                    report,
                    sequence,
                    id,
                    json,
                },
        } => return cmd_annotation_check(&project, report, *sequence, id, *json),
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
            return cmd::analysis::cmd_analyze_audio(
                &project,
                cmd::analysis::AnalyzeAudioArgs {
                    asset: *asset,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    window: window.as_deref(),
                    sample_rate: *sample_rate,
                    channels: *channels,
                    analyzer: analyzer.as_deref(),
                },
            );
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
            return cmd::analysis::cmd_detect(
                &project,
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
            );
        }
        Cmd::Analysis {
            action: AnalysisCmd::Import { asset, file },
        } => return cmd::analysis::cmd_import(&project, *asset, file),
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
            return cmd::analysis::cmd_analyze(
                &project,
                cmd::analysis::AnalyzeArgs {
                    asset: *asset,
                    start: start.as_deref(),
                    duration: duration.as_deref(),
                    fps: fps.as_deref(),
                    width: *width,
                    height: *height,
                },
            );
        }
        Cmd::Intent { action } => return cmd::intent::cmd_intent(&project, action),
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
            return cmd::frames::cmd_frames(
                &project,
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
            );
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
            return cmd::transcribe::cmd_transcribe(
                &project,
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
            );
        }
        Cmd::Sheet { .. } => return dispatch_sheet(&project, &cli.command),
        Cmd::Still {
            at,
            out,
            sequence,
            json,
        } => {
            return cmd::still::cmd_still(
                &project,
                cmd::still::StillArgs {
                    at,
                    out,
                    sequence: *sequence,
                    json: *json,
                },
            );
        }
        Cmd::Report { .. } => unreachable!("handled before project resolution"),
        Cmd::AnalysisAnalyzer { .. } => unreachable!("handled before project resolution"),
        Cmd::Job { action } => return cmd::job::cmd_job(&project, action),
        Cmd::ExportOtio {
            file,
            sequence,
            strict,
            bake_effects,
        } => return cmd_export_otio(&project, file, *sequence, *strict, *bake_effects),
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
            return cmd_import_edl(EdlImport {
                project: &project,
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
            });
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
            return cmd_import_atem(AtemImport {
                project: &project,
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
            });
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
            return cmd_import_otio(OtioImport {
                project: &project,
                file,
                media: media.as_deref(),
                fps: fps.as_deref(),
                remaps: remap,
                groups: group,
                append: *append,
                track: *track,
                size: size.as_deref(),
                force: *force,
            });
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
            return cmd_detect_edits(DetectArgs {
                project: &project,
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
            });
        }
        Cmd::Bench {
            runs,
            preset,
            parallel,
        } => return cmd::export::cmd_bench(&project, *runs, *preset, *parallel),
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
            return cmd_export(&project, output, *sequence, &options);
        }
        Cmd::Probe { file, json } => return cmd_probe(file, *json),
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
            return cmd_trim(
                input,
                in_point,
                out_point,
                output,
                (*encoder).into(),
                *copy,
                *crf,
                preset,
                bitrate,
            );
        }
        _ => {}
    }
    // Everything else is an edit: run it through the shared `:cmd` grammar.
    // `remove` and `speed` keep a tiny typed adapter because their CLI
    // positionals are ordered differently from the `:` spellings; every other
    // verb is parsed exactly as the TUI parses it.
    let action = catalog_action(&cli, &argv).map_err(anyhow::Error::msg)?;
    run_cli_action(&project, &action)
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

/// The catalog action a CLI [`Cmd`] names. `remove` and `speed` keep a tiny
/// typed adapter because their CLI positionals are ordered differently from
/// the `:` spellings; every other verb is parsed by the shared grammar.
fn catalog_action(cli: &Cli, argv: &[std::ffi::OsString]) -> Result<Action, String> {
    match &cli.command {
        Cmd::Remove { id, ripple } => Ok(Action::Delete {
            track: 0,
            target: Target::Clip(
                nle_core::SegmentId::new(*id)
                    .map_err(|e| format!("--id: {e}"))?
                    .get(),
            ),
            ripple: *ripple,
        }),
        Cmd::Speed { id, rate, track } => Ok(Action::SetSpeed {
            track: cli_index(*track, "--track")?,
            clip: nle_core::SegmentId::new(*id)
                .map_err(|e| format!("--id: {e}"))?
                .get(),
            rate: parse_speed_arg(rate).map_err(|e| e.to_string())?,
        }),
        _ => shared_action(argv),
    }
}

/// The action verb and its already-split tokens from the process argv. The
/// global `--project`/`-p` flag is stripped wherever clap allowed it; `--`
/// and everything after it stays for the grammar to treat as positional.
fn action_tokens(argv: &[std::ffi::OsString]) -> Result<(String, Vec<String>), String> {
    let mut tokens = Vec::new();
    let mut i = 1;
    let mut positional_only = false;
    while i < argv.len() {
        let arg = argv[i]
            .to_str()
            .ok_or_else(|| "command arguments must be UTF-8".to_string())?;
        if arg == "--" {
            positional_only = true;
        } else if !positional_only {
            if arg == "-p" || arg == "--project" {
                i += 2;
                continue;
            }
            if arg.starts_with("--project=") || (arg.starts_with("-p") && arg.len() > 2) {
                i += 1;
                continue;
            }
        }
        tokens.push(arg.to_string());
        i += 1;
    }
    if tokens.is_empty() {
        return Err("internal: not an action".to_string());
    }
    Ok((tokens.remove(0), tokens))
}

/// Parse a catalog verb with the `:cmd` grammar. The CLI has no playhead to
/// default from; `ParseDefaults` is already track 0 (CLI track 1) and no
/// clip.
fn shared_action(argv: &[std::ffi::OsString]) -> Result<Action, String> {
    let (verb, tokens) = action_tokens(argv)?;
    nle_core::action::parse_tokens(&verb, tokens, &nle_core::action::ParseDefaults::default())
        .map_err(|e| e.to_string())
}

// ------------------------------------------------------------ project cmds

/// `--fps` accepts `n/d`, a decimal NTSC rate, or a whole number.
pub(crate) fn parse_fps_arg(s: &str) -> Result<Seconds> {
    let rate = match parse_rate(s) {
        Some(rate) => rate,
        None => match s {
            "23.976" => Seconds::new(24000, 1001),
            "29.97" => Seconds::new(30000, 1001),
            "59.94" => Seconds::new(60000, 1001),
            _ => {
                let n: i64 = s.parse().with_context(|| {
                    format!("invalid --fps {s:?} (try 30000/1001, 29.97, or 24)")
                })?;
                Seconds::from_integer(n)
            }
        },
    };
    if rate <= Seconds::from_integer(0) {
        bail!("--fps must be positive (got {s:?})");
    }
    Ok(rate)
}

/// A speed is a positive percentage (`100` = normal, `50` = half, `200` = 2×).
/// The `:cmd` grammar parses the same argument through the same function.
fn parse_speed_arg(s: &str) -> Result<Seconds> {
    nle_core::SpeedPercent::parse(s)
        .map(nle_core::SpeedPercent::rate)
        .map_err(|e| anyhow::anyhow!(e.to_string()))
}

// ------------------------------------------------------------ media cmds (M0)

// ------------------------------------------------------------ trim (M0)

#[cfg(test)]
mod tests;
