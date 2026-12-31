//! Process-bound commands that are not imports: add, seek, export, detect.

use std::path::PathBuf;

use nle_core::action::{self, Action};
use nle_core::frame_of;

use crate::mpv::Mpv;

use super::super::super::actions::run_action;
use super::super::super::jobs::start_job;
use super::super::super::motion::fmt_timecode;
use super::super::super::{App, persist_playhead, secs};
use super::flags::{flag_time, flag_usize};

/// `:add FILE [--at T] [--in T --out T] [--track N]` — pool the file and
/// ripple-insert it (the CLI's `nile add`; here `--at` defaults to the
/// playhead, like every other command).
pub(crate) fn add_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    let file = match f.positional() {
        Some(p) => PathBuf::from(p),
        None => {
            return Some(
                "usage: :add FILE [--at T] [--in T --out T] [--track N] [--linked]".to_string(),
            );
        }
    };
    let mut track = app.active();
    let mut at = app.playhead;
    let mut in_point = None;
    let mut out_point = None;
    let mut linked = false;
    match (|| -> Result<(), String> {
        if let Some(n) = flag_usize(f, "track")? {
            track = crate::cmd::cli_index(n, "--track")?;
        }
        at = flag_time(f, "at")?.unwrap_or(at);
        in_point = f.take("in");
        out_point = f.take("out");
        linked = f.take_bool("linked");
        f.finish(":add FILE [--at T] [--in T --out T] [--track N] [--linked]")
            .map_err(|e| e.to_string())
    })() {
        Ok(()) => {}
        Err(e) => return Some(e),
    }
    if app.project.is_remote() {
        return Some("server owns this project — stop `nile serve` first".to_string());
    }
    if app.project_changed() {
        let file = app
            .foreign_file()
            .unwrap_or_else(|| "a session file".to_string());
        return Some(format!("not saved: {file} changed on disk"));
    }
    let playhead = frame_of(app.project.fps.as_ref(), app.playhead);
    let Some(kind) = app.project.timeline.track(track).map(|t| t.kind) else {
        return Some(format!("no track #{}", track + 1));
    };
    let Some(snapshot) = app.project.snapshot_document() else {
        return Some("server owns this project — stop `nile serve` first".to_string());
    };
    let mut snapshot = Some(snapshot);
    let staged = (|| -> Result<(Action, bool), String> {
        let document = app
            .project
            .document_mut()
            .ok_or_else(|| "server owns this project — stop `nile serve` first".to_string())?;
        let (action, imported) = stage_action(
            document,
            &file,
            add_stage(track, at, playhead, kind),
            in_point.as_deref(),
            out_point.as_deref(),
            linked,
        )?;
        // Preflight before saving: a paste the catalog refuses (a blend
        // boundary, say) must not persist the import.
        crate::cmd::project::paste_would_apply(document, &action, at)
            .map_err(|e| format!("add failed: {e}"))?;
        Ok((action, imported))
    })();
    let (action, imported) = match staged {
        Ok(v) => v,
        Err(message) => {
            if let Some(snapshot) = snapshot.take() {
                app.project.restore_document(snapshot);
            }
            return Some(message);
        }
    };
    if imported {
        // The probe may have taken seconds: re-check both shared files before
        // the pool/settings save, and restore the exact pre-command project,
        // stacks and settings if a shell got there first.
        if app.project_changed() {
            if let Some(snapshot) = snapshot.take() {
                app.project.restore_document(snapshot);
            }
            let file = app
                .foreign_file()
                .unwrap_or_else(|| "a session file".to_string());
            return Some(format!("not saved: {file} changed on disk"));
        }
        // A recorded pool addition lands on disk before the edit does, so
        // undo peels the insert and then the import. Both files are checked
        // before either is written (never a project-only half-transaction).
        if let Err(e) = app.project.save_project_and_history() {
            if let Some(snapshot) = snapshot.take() {
                app.project.restore_document(snapshot);
            }
            app.note_if_current();
            return Some(format!("save failed: {e}"));
        }
        // Only the two files this path wrote moved: re-stamping the register
        // too would hide a `nile yank` that landed while the probe ran, and
        // the `Paste` below writes the stale in-memory register over it.
        app.note_project();
        app.note_history();
    }
    run_action(app, player, &action);
    None
}

struct AddStage {
    track: usize,
    audio_track: Option<usize>,
    at: f64,
    playhead: i64,
    kind: nle_core::TrackKind,
}

fn add_stage(track: usize, at: f64, playhead: i64, kind: nle_core::TrackKind) -> AddStage {
    AddStage {
        track,
        audio_track: None,
        at,
        playhead,
        kind,
    }
}

fn stage_action(
    document: &mut nle_core::Document,
    file: &std::path::Path,
    stage: AddStage,
    in_point: Option<&str>,
    out_point: Option<&str>,
    linked: bool,
) -> Result<(Action, bool), String> {
    let stage_clip = crate::cmd::project::stage_clip;
    if !linked {
        let (scratch, imported) = stage_clip(
            document,
            file,
            in_point,
            out_point,
            stage.playhead,
            stage.kind,
        )
        .map_err(|e| format!("add failed: {e}"))?;
        return Ok((
            Action::Paste {
                track: stage.track,
                at: stage.at,
                ripple: true,
                segment: Some(scratch),
            },
            imported,
        ));
    }
    if stage.kind != nle_core::TrackKind::Video {
        return Err(":add --linked needs a video track".to_string());
    }
    let audio_track = stage
        .audio_track
        .or_else(|| {
            document
                .timeline
                .tracks
                .iter()
                .position(|t| t.kind == nle_core::TrackKind::Audio)
        })
        .ok_or_else(|| "no audio track for --linked — add one with :track add audio".to_string())?;
    let (video, imported_v) = stage_clip(
        document,
        file,
        in_point,
        out_point,
        stage.playhead,
        stage.kind,
    )
    .map_err(|e| format!("add failed: {e}"))?;
    let (audio, imported_a) = stage_clip(
        document,
        file,
        in_point,
        out_point,
        stage.playhead,
        nle_core::TrackKind::Audio,
    )
    .map_err(|e| format!("add failed: {e}"))?;
    Ok((
        Action::AddLinked {
            track: stage.track,
            audio_track,
            at: stage.at,
            video,
            audio,
        },
        imported_v || imported_a,
    ))
}

/// `:seek T` — move the playhead (and the monitor) to T. The stored
/// playhead follows immediately, so a shell and the TUI share one cursor
/// (`nile seek` reads the same slot).
pub(crate) fn seek_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    let at = match f.positional().or_else(|| f.take("at")) {
        Some(v) => v,
        None => return Some("usage: :seek T".to_string()),
    };
    if let Err(e) = f.finish(":seek T") {
        return Some(e.to_string());
    }
    let t = match nle_core::parse_signed_time(&at) {
        Ok(t) => secs(&t),
        Err(e) => return Some(format!("invalid time {at:?} ({e})")),
    };
    // Same clamp as every other seek: onto the timeline's last frame.
    app.seek_to(player, t.clamp(0.0, app.last_frame()));
    match persist_playhead(app) {
        Ok(true) => {}
        Ok(false) => {
            app.reload_pending = true;
            let file = app
                .foreign_file()
                .unwrap_or_else(|| "the project file".to_string());
            return Some(format!("not saved: {file} changed on disk — reloading"));
        }
        Err(e) => return Some(format!("save failed: {e}")),
    }
    Some(format!(
        "playhead → {}",
        fmt_timecode(app.playhead, app.project.fps.as_ref())
    ))
}

/// `:export -o FILE [--preset preview|balanced|max] [--encoder …]
/// [--encoder-preset P] [--crf N] [--bitrate B]` — render in a worker; the
/// monitor keeps playing and the notice lands when ffmpeg finishes.
pub(crate) fn export_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    use crate::cmd::export::{ExportOptions, QualityPreset};

    const USAGE: &str = "usage: :export -o FILE [--preset preview|balanced|max] \
        [--encoder cpu|vaapi|qsv|videotoolbox|vt|x265|svtav1] [--encoder-preset P] \
        [--crf N] [--bitrate B] [--parallel N] [--gain-db DB]";
    let output = match f.take("out").or_else(|| f.positional()) {
        Some(o) => PathBuf::from(o),
        None => return Some(USAGE.to_string()),
    };
    // No `--preset` leaves the tier to the active sequence's stored default;
    // `run_export` resolves it. An explicit flag still wins.
    let preset = match f.take("preset") {
        None => None,
        Some(value) => match QualityPreset::parse(&value) {
            Some(preset) => Some(preset),
            None => {
                return Some(format!(
                    "--preset expects preview|balanced|max, got {value:?}"
                ));
            }
        },
    };
    let encoder = match f.take("encoder").as_deref() {
        None => None,
        Some("cpu") => Some(crate::Encoder::Cpu),
        Some("vaapi") => Some(crate::Encoder::Vaapi),
        Some("qsv") => Some(crate::Encoder::Qsv),
        Some("videotoolbox") | Some("vt") => Some(crate::Encoder::VideoToolbox),
        Some("x265") => Some(crate::Encoder::X265),
        Some("svtav1") | Some("svt-av1") => Some(crate::Encoder::SvtAv1),
        Some(other) => {
            return Some(format!(
                "--encoder expects cpu|vaapi|qsv|videotoolbox|x265|svtav1, got {other:?}"
            ));
        }
    };
    let crf = match f.take("crf") {
        Some(v) => match v.parse() {
            Ok(crf) if crf <= 51 => Some(crf),
            _ => return Some("--crf expects a number 0-51".to_string()),
        },
        None => None,
    };
    let encoder_preset = f.take("encoder-preset");
    let bitrate = f.take("bitrate");
    let parallel = match f.take("parallel") {
        Some(v) => match v.parse() {
            Ok(n) => Some(n),
            Err(_) => return Some("--parallel expects a number".to_string()),
        },
        None => None,
    };
    let gain_db = match f.take("gain-db") {
        Some(v) => match v.parse() {
            Ok(gain) => Some(gain),
            Err(_) => return Some("--gain-db expects a number".to_string()),
        },
        None => None,
    };
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    let options = ExportOptions {
        preset,
        encoder,
        crf,
        encoder_preset,
        bitrate,
        parallel,
        use_cache: true,
        gain_db,
    };
    let notice = format!("exporting to {}…", output.display());
    let Some(job) = start_job(app, "export", false) else {
        return Some("a job is already running — wait for it".to_string());
    };
    let project_path = app.project.path().to_path_buf();
    std::thread::spawn(move || {
        let result = crate::cmd::export::run_export(&project_path, &output, None, &options, true)
            .map_err(|e| e.to_string());
        let _ = job.send(result);
    });
    Some(notice)
}

/// `:detect FILE [--threshold T] [--min-shot S] [--black-min S]
/// [--no-gaps] [--fps R] [--video-only] [--list] [--append] [--track N]
/// [--force]` — the CLI's `detect-edits`, in a worker (it can chew
/// through minutes of footage). The project reloads when it lands.
pub(crate) fn detect_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :detect FILE [--threshold T] [--min-shot S] [--black-min S] \
[--no-gaps] [--fps R] [--video-only] [--list] [--append] [--track N] [--force]";
    let file = match f.positional() {
        Some(p) => PathBuf::from(p),
        None => return Some(USAGE.to_string()),
    };
    let threshold = f
        .take("threshold")
        .and_then(|s| s.parse().ok())
        .unwrap_or(0.4);
    let min_shot = f.take("min-shot").unwrap_or_else(|| "0.5".to_string());
    let black_min = f.take("black-min").unwrap_or_else(|| "0.1".to_string());
    let no_gaps = f.take_bool("no-gaps");
    let fps = f.take("fps");
    let video_only = f.take_bool("video-only");
    let list = f.take_bool("list");
    let append = f.take_bool("append");
    let track = match flag_usize(f, "track") {
        Ok(track) => track,
        Err(error) => return Some(error.to_string()),
    };
    let force = f.take_bool("force");
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    let reload = !list;
    let notice = format!("detecting cuts in {}…", file.display());
    let Some(job) = start_job(app, "detect-edits", reload) else {
        return Some("a job is already running — wait for it".to_string());
    };
    let project_path = app.project.path().to_path_buf();
    std::thread::spawn(move || {
        let result = crate::cmd::detect::detect_edits_work(crate::cmd::detect::DetectArgs {
            project: &project_path,
            file: &file,
            threshold,
            min_shot: &min_shot,
            black_min: &black_min,
            no_gaps,
            fps: fps.as_deref(),
            video_only,
            list,
            append,
            track,
            force,
        })
        .map_err(|e| e.to_string())
        .map(|r| {
            for w in &r.warnings {
                crate::log::line(w);
            }
            r.summary
        });
        let _ = job.send(result);
    });
    Some(notice)
}
