//! The `:` line: the command grammar is the CLI grammar, so most lines turn
//! into an `Action` through `action::parse`. The few process-bound commands
//! (import, export, detect, EDL/OTIO) start a background job instead.

use std::path::PathBuf;
use std::time::Duration;

use crossterm::event::{KeyCode, KeyEvent};

use nle_core::action::{self, Action, ParseDefaults, ParseError};
use nle_core::timeline::Segment;
use nle_core::{frame_of, track_label};

use crate::mpv::Mpv;

use super::super::actions::{clip_under, persist_and_refresh, run_action, select_sequence};
use super::super::jobs::{open_jobs, start_import, start_job};
use super::super::keys::pool::{leave_pool_command, restore_pool_command};
use super::super::motion::fmt_timecode;
use super::super::{App, CheckMark, Mode, persist_playhead, secs};
/// The `:` commands, shown by `:help` and in the Command-mode cheat-sheet.
/// The edit commands are the CLI's, flag for flag (`--at` defaults to the
/// playhead here).
pub(crate) const COMMAND_HELP: &str = "commands — :trim-in|out · :split · :gap · :transition · :effect · :delete · :yank · :paste · :extend · :speed · :undo · :redo · :seek · :track · :sequence · :media · :cache · :filmstrip · :import · :add · :show · :purge · :detect · :edl-import · :otio-import · :annotation · :note · :export · :jobs · :w · :q";

/// Split a `:import` argument string into paths. Quoted paths keep their
/// spaces; a backslash escapes the next character, so `a\ b.mp4` works too.
pub(crate) fn split_paths(input: &str) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        match quote {
            Some(q) => {
                if ch == q {
                    quote = None;
                } else if q == '"' && ch == '\\' {
                    escaped = true;
                } else {
                    cur.push(ch);
                }
            }
            None => match ch {
                '\'' | '"' => quote = Some(ch),
                '\\' => escaped = true,
                c if c.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                c => cur.push(c),
            },
        }
    }
    if escaped {
        return Err("trailing backslash".to_string());
    }
    if let Some(q) = quote {
        return Err(format!("unterminated {q} quote"));
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    Ok(out)
}

/// `:import PATH|DIR …` — expand paths/directories, then probe them on a
/// worker. The pool write is one undo step (`u` removes the whole batch).
pub(crate) fn import_command(app: &mut App, cmd: &str) -> String {
    // `io_command` already matched the verb case-insensitively; take the rest
    // of the line rather than re-stripping the literal `import` (`:IMPORT`
    // used to look argument-less).
    let rest = cmd
        .split_once(char::is_whitespace)
        .map(|(_, rest)| rest.trim())
        .unwrap_or("");
    if rest.is_empty() {
        return "usage: :import PATH|DIR … (Tab completes paths)".to_string();
    }
    let args = match split_paths(rest) {
        Ok(args) => args,
        Err(e) => return format!("import: {e}"),
    };
    if args.is_empty() {
        return "usage: :import PATH|DIR … (Tab completes paths)".to_string();
    }
    let paths = args.into_iter().map(PathBuf::from).collect();
    match start_import(app, paths) {
        Ok(notice) => notice,
        Err(e) => e,
    }
}

/// The front-end's own (non-edit) commands: queries, imports, and the two
/// long renders. Everything the *model* can do is an [`Action`] above;
/// these need processes (ffprobe/ffmpeg) or print state. Same flags as
/// the CLI, via the shared tokenizer.
pub(crate) fn io_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    let (verb, mut f) = match action::split_args(cmd) {
        Ok(v) => v,
        Err(e) => return Some(e.to_string()),
    };
    if app.project.is_remote()
        && matches!(
            verb.as_str(),
            "add" | "detect" | "edl-import" | "otio-import"
        )
    {
        return Some("server owns this project — stop `nile serve` first".to_string());
    }
    match verb.as_str() {
        "import" => Some(import_command(app, cmd)),
        "annotation" => Some(annotation_command(app, &mut f)),
        "show" => Some(show_command(app)),
        "media" => Some(media_ls_command(app)),
        "track" => Some(track_ls_command(app)),
        "sequence" => sequence_command(app, player, &mut f),
        "cache" => cache_command(app, &mut f),
        "filmstrip" => filmstrip_command(app, &mut f),
        "reload" => {
            app.reload_requested = true;
            None
        }
        "add" => add_command(app, player, &mut f),
        "jobs" => {
            // Leaving the pool must hand the monitor back to the timeline,
            // exactly like any other command typed there. The panel owns its
            // notice; returning None keeps it.
            leave_pool_command(app, player);
            open_jobs(app);
            None
        }
        "seek" => seek_command(app, player, &mut f),
        "export" => export_command(app, &mut f),
        "detect" => detect_command(app, &mut f),
        "edl-import" => edl_import_command(app, &mut f),
        "otio-import" => otio_import_command(app, &mut f),
        other => Some(format!("unknown command: {other}  (try :help)")),
    }
}

/// A repeatable option value, parsed: `--at T`-style flags the io
/// commands accept. `None` = absent.
pub(crate) fn flag_time(f: &mut action::Flags, name: &str) -> Result<Option<f64>, String> {
    match f.take(name) {
        Some(v) => nle_core::parse_signed_time(&v)
            .map(|t| Some(secs(&t)))
            .map_err(|e| format!("invalid --{name} {v:?} ({e})")),
        None => Ok(None),
    }
}

pub(crate) fn flag_usize(f: &mut action::Flags, name: &str) -> Result<Option<usize>, String> {
    match f.take(name) {
        Some(v) => v
            .parse()
            .map(Some)
            .map_err(|_| format!("--{name} expects a number, got {v:?}")),
        None => Ok(None),
    }
}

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
        None => return Some("usage: :add FILE [--at T] [--in T --out T] [--track N]".to_string()),
    };
    let mut track = app.active();
    let mut at = app.playhead;
    let mut in_point = None;
    let mut out_point = None;
    match (|| -> Result<(), String> {
        if let Some(n) = flag_usize(f, "track")? {
            track = crate::cmd::cli_index(n, "--track")?;
        }
        at = flag_time(f, "at")?.unwrap_or(at);
        in_point = f.take("in");
        out_point = f.take("out");
        f.finish(":add FILE [--at T] [--in T --out T] [--track N]")
            .map_err(|e| e.to_string())
    })() {
        Ok(()) => {}
        Err(e) => return Some(e),
    }
    if app.project.is_remote() {
        return Some("server owns this project — stop `nile serve` first".to_string());
    }
    let playhead = frame_of(app.project.fps.as_ref(), app.playhead);
    let Some(kind) = app.project.timeline.track(track).map(|t| t.kind) else {
        return Some(format!("no track #{}", track + 1));
    };
    let Some(document) = app.project.document_mut() else {
        return Some("server owns this project — stop `nile serve` first".to_string());
    };
    let (scratch, imported) = match crate::cmd::project::stage_clip(
        document,
        &file,
        in_point.as_deref(),
        out_point.as_deref(),
        playhead,
        kind,
    ) {
        Ok(v) => v,
        Err(e) => return Some(format!("add failed: {e}")),
    };
    if imported {
        // A recorded pool addition lands on disk before the edit does, so
        // undo peels the insert and then the import.
        if let Err(e) = app.project.save_project() {
            return Some(format!("save failed: {e}"));
        }
        if let Err(e) = app.project.save_history() {
            return Some(format!("history save failed: {e}"));
        }
        app.note_seen();
    }
    run_action(
        app,
        player,
        &Action::Paste {
            track,
            at,
            ripple: true,
            segment: Some(scratch),
        },
    );
    None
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
            let file = app.foreign_file().unwrap_or("the project file").to_string();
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
        [--crf N] [--bitrate B] [--parallel N]";
    let output = match f.take("out").or_else(|| f.positional()) {
        Some(o) => PathBuf::from(o),
        None => return Some(USAGE.to_string()),
    };
    let preset = match f.take("preset").as_deref() {
        None | Some("balanced") => QualityPreset::Balanced,
        Some("preview") => QualityPreset::Preview,
        Some("max") => QualityPreset::Max,
        Some(other) => {
            return Some(format!(
                "--preset expects preview|balanced|max, got {other:?}"
            ));
        }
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
    const USAGE: &str = "usage: :detect FILE [--append] [--list] [--threshold T] [--force]";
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

/// `:edl-import FILE --media DIR [--fps R] [--src-offset TC] [--map
/// REEL=PATH] [--group NAME=FILE,FILE] [--append] [--track N] [--size WxH]
/// [--force]` — build a project from a CMX3600 EDL (the CLI's `import-edl`);
/// the open project reloads when it lands.
pub(crate) fn edl_import_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :edl-import FILE --media DIR [--fps R] [--src-offset TC] \
         [--map REEL=PATH] [--group NAME=FILE,FILE] [--append] [--track N] [--size WxH] [--force]";
    let file = match f.positional() {
        Some(p) => PathBuf::from(p),
        None => return Some(USAGE.to_string()),
    };
    let media = match f.take("media") {
        Some(d) => PathBuf::from(d),
        None => return Some(USAGE.to_string()),
    };
    let fps = f.take("fps");
    let src_offset = f
        .take("src-offset")
        .unwrap_or_else(|| "00:00:00:00".to_string());
    let map = f.take_all("map");
    let group = f.take_all("group");
    let append = f.take_bool("append");
    let track = match flag_usize(f, "track") {
        Ok(track) => track,
        Err(error) => return Some(error.to_string()),
    };
    let size = f.take("size");
    let force = f.take_bool("force");
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    if append && force {
        return Some(
            "--append and --force are mutually exclusive: --append adds to the existing project, --force replaces it"
                .to_string(),
        );
    }
    if track.is_some() && !append {
        return Some("--track needs --append".to_string());
    }
    let groups = match crate::cmd::import::parse_group_specs(&group) {
        Ok(groups) => groups,
        Err(e) => return Some(e.to_string()),
    };
    let notice = format!("importing {}…", file.display());
    let Some(job) = start_job(app, "edl-import", true) else {
        return Some("a job is already running — wait for it".to_string());
    };
    let project_path = app.project.path().to_path_buf();
    std::thread::spawn(move || {
        let result = crate::cmd::import::import_edl_work(crate::cmd::import::EdlImport {
            project: &project_path,
            file: &file,
            media: &media,
            fps: fps.as_deref(),
            src_offset: &src_offset,
            maps: &map,
            groups: &groups,
            append,
            track,
            size: size.as_deref(),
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

/// `:otio-import FILE [--media DIR] [--fps R] [--remap OLD=NEW]
/// [--group NAME=FILE,FILE] [--append] [--track N] [--size WxH] [--force]` —
/// build a project from an OpenTimelineIO timeline (the CLI's `import-otio`);
/// the open project reloads when it lands.
pub(crate) fn otio_import_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :otio-import FILE [--media DIR] [--fps R] [--remap OLD=NEW] \
         [--group NAME=FILE,FILE] [--append] [--track N] [--size WxH] [--force]";
    let file = match f.positional() {
        Some(p) => PathBuf::from(p),
        None => return Some(USAGE.to_string()),
    };
    let media = f.take("media").map(PathBuf::from);
    let fps = f.take("fps");
    let remap = f.take_all("remap");
    let group = f.take_all("group");
    let append = f.take_bool("append");
    let track = match flag_usize(f, "track") {
        Ok(track) => track,
        Err(error) => return Some(error.to_string()),
    };
    let size = f.take("size");
    let force = f.take_bool("force");
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    if append && force {
        return Some(
            "--append and --force are mutually exclusive: --append adds to the existing project, --force replaces it"
                .to_string(),
        );
    }
    if track.is_some() && !append {
        return Some("--track needs --append".to_string());
    }
    let groups = match crate::cmd::import::parse_group_specs(&group) {
        Ok(groups) => groups,
        Err(e) => return Some(e.to_string()),
    };
    let notice = format!("importing {}…", file.display());
    let Some(job) = start_job(app, "otio-import", true) else {
        return Some("a job is already running — wait for it".to_string());
    };
    let project_path = app.project.path().to_path_buf();
    std::thread::spawn(move || {
        let result = crate::cmd::import::import_otio_work(crate::cmd::import::OtioImport {
            project: &project_path,
            file: &file,
            media: media.as_deref(),
            fps: fps.as_deref(),
            remaps: &remap,
            groups: &groups,
            append,
            track,
            size: size.as_deref(),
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

/// The `:` parser's defaults: the playhead, the active track, and the
/// clip under the playhead — so `:delete`, `:split`, `:speed` need no
/// `--at`/`--track`/`--clip` (the CLI passes every flag explicitly).
pub(crate) fn parse_defaults(app: &App) -> ParseDefaults {
    ParseDefaults {
        at: Some(app.playhead),
        track: app.active(),
        clip: clip_under(&app.project, app.playhead, app.active()).map(|c| c.id),
    }
}

/// Whether a `:` line only changes the view (never the timeline), so a line
/// opened from the pool can keep the panel instead of handing the monitor
/// back. Reads the same tokenizer/dispatch as `io_command`, so the verb
/// classification cannot drift from the grammar.
fn view_only(cmd: &str) -> bool {
    match action::split_args(cmd) {
        Ok((verb, _)) => verb == "filmstrip",
        // The tokenizer rejects a malformed line before the dispatcher can see
        // its verb (`:filmstrip --on`, an unterminated quote). It still belongs
        // to the view toggle: keep the syntax notice in the pool instead of
        // replacing it with "timeline reloaded". Only the first word must
        // match; the rest is the error being reported.
        Err(_) => cmd
            .split_whitespace()
            .next()
            .is_some_and(|verb| verb.eq_ignore_ascii_case("filmstrip")),
    }
}

pub(crate) fn command_key(app: &mut App, player: &dyn Mpv, buf: String, key: KeyEvent) {
    match key.code {
        KeyCode::Enter => {
            let cmd = buf.trim().to_string();
            let quitting = matches!(cmd.as_str(), "q" | "q!" | "quit" | "wq");
            // Decide before running: `run_command` may switch to the jobs panel.
            let keep_pool = app.command_from_pool.is_some() && view_only(&cmd);
            if let Some(msg) = run_command(app, player, &cmd) {
                app.set_message(&msg);
            }
            if !quitting && !matches!(app.mode, Mode::Jobs(_)) {
                // A view toggle from the pool leaves the panel (and the asset
                // preview) in place, so its notice is not overwritten by
                // "timeline reloaded". Every other command hands the monitor
                // back to the timeline.
                if !(keep_pool && restore_pool_command(app)) {
                    app.mode = Mode::Normal;
                    leave_pool_command(app, player);
                }
            }
            // else: keep the command text visible while exiting
        }
        KeyCode::Esc => {
            app.mode = Mode::Normal;
            leave_pool_command(app, player);
        }
        KeyCode::Backspace => {
            let mut b = buf;
            b.pop();
            app.mode = Mode::Command(b)
        }
        KeyCode::Tab => {
            if let Some(done) = super::complete::complete_path(&buf) {
                app.mode = Mode::Command(done.buffer);
                if let Some(note) = done.note {
                    app.set_message(&note);
                }
            } else {
                app.mode = Mode::Command(buf);
            }
        }
        KeyCode::Char(c) => app.mode = Mode::Command(buf + &c.to_string()),
        _ => app.mode = Mode::Command(buf),
    }
}

/// Run one `:cmd`, returning a notice for the commands that don't set one
/// themselves (built-ins and queries). Every edit is an [`Action`] — the
/// same values the keybinds and the CLI build — so the `:cmd` line and
/// `nile …` can't drift apart.
pub(crate) fn run_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    match cmd {
        "" => None,
        "q" | "q!" | "quit" | "wq" => {
            app.quit = true;
            None
        }
        "w" | "write" => Some("edits save automatically — nothing to save".to_string()),
        "help" | "?" => Some(COMMAND_HELP.to_string()),
        cmd if cmd == "note" || cmd.starts_with("note ") => note_command(app, player, cmd),
        _ => match action::parse(cmd, &parse_defaults(app)) {
            Ok(action) => {
                // A new track becomes the active one (where the next
                // edit goes) — `:track add` used to do this inline.
                let is_add = matches!(action, Action::TrackAdd { .. });
                if run_action(app, player, &action) && is_add {
                    app.active_track = app.project.timeline.tracks.len().saturating_sub(1);
                    app.save_session_state();
                }
                None
            }
            // The verb is an edit, the arguments are not: a refusal.
            Err(ParseError::Invalid(msg)) => {
                app.fail(&msg);
                Some(msg)
            }
            // Not an edit action: the front-end's own (query/IO) commands.
            Err(ParseError::Unknown(_)) => io_command(app, player, cmd),
        },
    }
}

/// `:note TEXT` — a note on the clip under the playhead, anchored to its
/// source time (so later edits cannot move it).
fn note_command(app: &mut App, player: &dyn Mpv, cmd: &str) -> Option<String> {
    let text = cmd
        .split_once(char::is_whitespace)
        .map(|(_, rest)| rest.trim())
        .unwrap_or("");
    if text.is_empty() {
        return Some("usage: :note TEXT (anchors the clip under the playhead)".to_string());
    }
    let track = match app.project.timeline.track(app.active_track) {
        Some(track) => track,
        None => return Some("no active track".to_string()),
    };
    let at = nle_core::grid_time(app.project.fps.as_ref(), app.playhead);
    let Some(index) = track.index_at(at) else {
        return Some("the timeline is empty — move onto a clip".to_string());
    };
    let clip = match &track.segments[index] {
        Segment::Clip(clip) => clip,
        Segment::Gap(_) => {
            return Some("the playhead is on a gap — move it onto a clip".to_string());
        }
        Segment::Transition(_) => {
            return Some("the playhead is on a blend — move it onto a clip".to_string());
        }
    };
    let source = clip.source_at(at - track.start_of(index));
    let action = Action::AnnotationAdd {
        anchor: nle_core::Anchor::Source {
            source: nle_core::SourceRef::Asset { id: clip.asset },
            time: source,
        },
        kind: nle_core::AnnotationKind::Note {
            text: text.to_string(),
        },
    };
    run_action(app, player, &action);
    None
}

/// `:annotation ls` — a short count in the message line, one line per
/// annotation in the log. Mutations are catalog actions (`:annotation add`,
/// `rm`, `resolve`) parsed by `action::parse`; `check` evaluates them.
fn annotation_command(app: &mut App, f: &mut action::Flags) -> String {
    // `action::parse` owns add/rm/resolve; `ls` and `check` fall through here.
    if f.positional().as_deref() == Some("check") {
        return annotation_check_command(app, f);
    }
    let sequence = match f.take("sequence") {
        Some(value) => match value.parse::<u32>() {
            Ok(id) => id,
            Err(_) => return format!("--sequence expects a number, got {value:?}"),
        },
        None => app.project.active_id(),
    };
    if let Err(e) = f.finish(":annotation ls [--sequence N]") {
        return e.to_string();
    }
    if app.project.sequence(sequence).is_none() {
        return format!("sequence #{sequence} not found");
    }
    let annotations: Vec<&nle_core::Annotation> = app
        .project
        .annotations
        .iter()
        .filter(|a| a.sequence == sequence)
        .collect();
    if annotations.is_empty() {
        return format!("no annotations on sequence #{sequence}");
    }
    for annotation in &annotations {
        crate::log::line(&format!(
            "#{} [{}] {} {} {:?}",
            annotation.id,
            match annotation.status {
                nle_core::AnnotationStatus::Open => "open",
                nle_core::AnnotationStatus::Resolved => "resolved",
            },
            annotation.label(),
            crate::cmd::project::annotation_anchor_label(&app.project, annotation),
            annotation.text().unwrap_or(""),
        ));
    }
    format!(
        "{} annotation(s) on sequence #{sequence} — details in the log",
        annotations.len()
    )
}

/// `:annotation check --report FILE [--sequence N] [--id N]` — evaluate the
/// expectations on the report's sequence against a finished render.
///
/// A query, not an edit: nothing is written and there is no undo entry or
/// keybinding. The seam ([`crate::cmd::check::check_with`]) owns the rules;
/// this only decides how the TUI shows them — every `format_human` line in
/// the log, its summary in the message line, and the verdicts kept in
/// [`App::checks`] under the **report's** sequence for the marker row.
fn annotation_check_command(app: &mut App, f: &mut action::Flags) -> String {
    const USAGE: &str = "usage: :annotation check --report FILE [--sequence N] [--id N]";
    let report = match f.take("report") {
        Some(path) => PathBuf::from(path),
        None => return USAGE.to_string(),
    };
    let sequence = match f.take("sequence") {
        Some(value) => match value.parse::<u32>() {
            Ok(id) => Some(id),
            Err(_) => return format!("--sequence expects a number, got {value:?}"),
        },
        None => None,
    };
    // Repeatable, like the CLI's ids: `--id 3 --id 5` narrows to those two.
    let mut ids = Vec::new();
    for value in f.take_all("id") {
        match value.parse::<u32>() {
            Ok(id) => ids.push(id),
            Err(_) => return format!("--id expects a number, got {value:?}"),
        }
    }
    if let Err(e) = f.finish(USAGE) {
        return e.to_string();
    }
    // A missing/corrupt report or a mismatched sequence is a message, never a
    // panic: the previous verdicts stay, so a typo does not wipe the marks.
    let report = match crate::cmd::check::check_with(
        &app.project,
        app.project.path(),
        &report,
        sequence,
        &ids,
    ) {
        Ok(report) => report,
        Err(e) => return format!("check failed: {e}"),
    };
    let lines = crate::cmd::check::format_human(&report);
    for line in &lines {
        crate::log::line(line);
    }
    // Keep only what the marker row can place: a verdict whose anchor still
    // resolves. The row joins these ids against the annotations of whichever
    // sequence is active, and the key is the report's sequence, so a check
    // made for another sequence survives a switch and shows when it returns.
    app.checks.insert(
        report.sequence(),
        report
            .checks()
            .iter()
            .filter_map(|check| {
                let span = check.span?;
                Some((
                    check.id,
                    CheckMark {
                        result: check.result,
                        start: secs(&span.start),
                    },
                ))
            })
            .collect(),
    );
    // The last `format_human` line is the summary: reusing it keeps the log
    // and the message from wording the same counts two different ways.
    lines.last().cloned().unwrap_or_default()
}

/// `:show` — the summary line; the full segment dump goes to the log.
pub(crate) fn show_command(app: &App) -> String {
    let report = crate::cmd::project::show_report(&app.project);
    crate::log::line(&report);
    report.lines().next().unwrap_or_default().to_string()
}

/// `:media ls` — pool summary; the per-asset listing goes to the log.
pub(crate) fn media_ls_command(app: &App) -> String {
    let used = app
        .project
        .media
        .iter()
        .filter(|a| !app.project.asset_usage(a.id).is_empty())
        .count();
    for a in &app.project.media {
        crate::log::line(&format!("asset #{} {}", a.id, a.path.display()));
    }
    format!("{} asset(s) · {used} in use", app.project.media.len())
}

/// `:sequence [ls|N|use N|add NAME [--width W --height H --fps RATE]
/// |derive --from N --name NAME [--size WxH] [--fps RATE]]` — list, switch,
/// add, or snapshot-copy sequences. Switching is session state: it saves the
/// project (active + playhead), switches undo, and reloads the monitor.
pub(crate) fn sequence_command(
    app: &mut App,
    player: &dyn Mpv,
    f: &mut action::Flags,
) -> Option<String> {
    const USAGE: &str = "usage: :sequence [ls|N|use N|add NAME [--width W --height H --fps RATE]|derive --from N --name NAME [--size WxH] [--fps RATE]|audio [--normalize [BOOL] --fade-in S --fade-out S]]";
    const AUDIO_USAGE: &str =
        "usage: :sequence audio [--normalize [BOOL]] [--fade-in S] [--fade-out S]";
    let verb = f.positional();
    match verb.as_deref() {
        None | Some("ls") => {
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let active = app.project.active_id();
            let lines: Vec<String> = app
                .project
                .sequences
                .iter()
                .map(|sequence| {
                    let mark = if sequence.id == active { "*" } else { " " };
                    format!("{mark}#{} {}", sequence.id, sequence.name)
                })
                .collect();
            for line in &lines {
                crate::log::line(line);
            }
            Some(format!(
                "{} sequence(s) · {}",
                lines.len(),
                lines.join(" · ")
            ))
        }
        Some("use") => {
            let Some(id) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => return Some(format!("sequence id expects a number, got {id:?}")),
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            select_sequence(app, player, id)
        }
        Some("audio") => {
            let normalize = match f.take_opt("normalize") {
                None => None,
                Some(None) => Some(true),
                Some(Some(value)) => match value.as_str() {
                    "true" => Some(true),
                    "false" => Some(false),
                    _ => {
                        return Some(format!("--normalize expects true|false, got {value:?}"));
                    }
                },
            };
            let parse_fade = |name: &str, f: &mut action::Flags| match f.take(name) {
                Some(value) => nle_core::parse_time(&value)
                    .map(Some)
                    .map_err(|e| format!("invalid --{name} {value:?} ({e})")),
                None => Ok(None),
            };
            let fade_in = match parse_fade("fade-in", f) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            let fade_out = match parse_fade("fade-out", f) {
                Ok(v) => v,
                Err(e) => return Some(e),
            };
            if let Err(e) = f.finish(AUDIO_USAGE) {
                return Some(e.to_string());
            }
            if normalize.is_none() && fade_in.is_none() && fade_out.is_none() {
                let sequence = app.project.active_sequence();
                return Some(format!(
                    "#{} {} · audio {}",
                    sequence.id,
                    sequence.name,
                    sequence.audio.summary()
                ));
            }
            let mut audio = app.project.audio;
            if let Some(normalize) = normalize {
                audio.normalize = normalize;
            }
            if let Some(fade_in) = fade_in {
                audio.fade_in = fade_in;
            }
            if let Some(fade_out) = fade_out {
                audio.fade_out = fade_out;
            }
            match app.project.set_audio(audio) {
                Ok(desc) => {
                    // `set_audio` already wrote both sidecars; mark them seen
                    // before the standard refresh so it does not read our own
                    // write as a foreign change and refuse to save.
                    app.note_seen();
                    if !persist_and_refresh(app, player) {
                        return None;
                    }
                    Some(desc)
                }
                Err(e) => Some(format!("audio failed: {e}")),
            }
        }
        Some("add") => {
            let Some(name) = f.positional() else {
                return Some(USAGE.to_string());
            };
            let parse_u32 = |flag: &str, value: Option<String>| match value {
                Some(v) => v
                    .parse::<u32>()
                    .map(Some)
                    .map_err(|_| format!("--{flag} expects a number, got {v:?}")),
                None => Ok(None),
            };
            let width = match parse_u32("width", f.take("width")) {
                Ok(w) => w,
                Err(e) => return Some(e),
            };
            let height = match parse_u32("height", f.take("height")) {
                Ok(h) => h,
                Err(e) => return Some(e),
            };
            let video = match (width, height) {
                (Some(width), Some(height)) => Some(nle_core::VideoSettings { width, height }),
                (None, None) => None,
                _ => return Some("--width and --height go together".to_string()),
            };
            if video
                .as_ref()
                .is_some_and(|video| video.width == 0 || video.height == 0)
            {
                return Some("--width and --height must be non-zero".to_string());
            }
            let fps = match f.take("fps") {
                Some(rate) => match crate::parse_fps_arg(&rate) {
                    Ok(rate) => Some(rate),
                    Err(e) => return Some(format!("{e}")),
                },
                None => None,
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let id = match app.project.add_sequence(name.clone(), fps, video) {
                Ok(id) => id,
                Err(e) => return Some(e.to_string()),
            };
            if !persist_and_refresh(app, player) {
                return None;
            }
            Some(format!(
                "sequence #{id} {name} added (not active — `:sequence use {id}`)"
            ))
        }
        Some("derive") => {
            let from = match f.take("from") {
                Some(value) => match value.parse::<u32>() {
                    Ok(id) => id,
                    Err(_) => return Some(format!("--from expects a number, got {value:?}")),
                },
                None => return Some(USAGE.to_string()),
            };
            let Some(name) = f.take("name") else {
                return Some(USAGE.to_string());
            };
            let video = match f.take("size") {
                Some(size) => match crate::cmd::import::parse_size_arg(&size) {
                    Ok((width, height)) => Some(nle_core::VideoSettings { width, height }),
                    Err(e) => return Some(e.to_string()),
                },
                None => None,
            };
            let fps = match f.take("fps") {
                Some(rate) => match crate::parse_fps_arg(&rate) {
                    Ok(rate) => Some(rate),
                    Err(e) => return Some(e.to_string()),
                },
                None => None,
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            let id = match app.project.derive_sequence(from, name.clone(), fps, video) {
                Ok(id) => id,
                Err(e) => return Some(e.to_string()),
            };
            if !persist_and_refresh(app, player) {
                return None;
            }
            Some(format!(
                "sequence #{id} {name} derived from #{from} (not active — `:sequence use {id}`)"
            ))
        }
        Some(id) => {
            let id = match id.parse::<u32>() {
                Ok(id) => id,
                Err(_) => {
                    return Some(format!("unknown sequence command: {id} — {USAGE}"));
                }
            };
            if let Err(e) = f.finish(USAGE) {
                return Some(e.to_string());
            }
            select_sequence(app, player, id)
        }
    }
}

/// `:track ls` — one line per track (the label carries the number).
pub(crate) fn track_ls_command(app: &App) -> String {
    app.project
        .timeline
        .tracks
        .iter()
        .enumerate()
        .map(|(i, t)| {
            let mute = if t.muted { " (muted)" } else { "" };
            format!(
                "{} {} seg{mute}",
                track_label(&app.project, i),
                t.segments.len()
            )
        })
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `:filmstrip [on|off]` — toggle the two-row timeline strips. Session-only;
/// `--dump` and tests start compact.
pub(crate) fn filmstrip_command(app: &mut App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :filmstrip [on|off]";
    let on = match f.positional().as_deref() {
        None => !app.filmstrip_enabled,
        Some("on") => true,
        Some("off") => false,
        Some(other) => return Some(format!(":filmstrip expects on|off, got {other:?}")),
    };
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    app.set_filmstrips(on);
    None
}

/// `:cache prune [--days N] [--dry-run]` — delete old proxy renders. Not an
/// edit: it touches no project state and has no undo.
pub(crate) fn cache_command(app: &App, f: &mut action::Flags) -> Option<String> {
    const USAGE: &str = "usage: :cache prune [--days N] [--dry-run]";
    let Some(verb) = f.positional() else {
        return Some(USAGE.to_string());
    };
    if verb != "prune" {
        return Some(format!("unknown cache command: {verb} — {USAGE}"));
    }
    let days = match f.take("days") {
        Some(v) => match v.parse::<u64>() {
            Ok(d) if d > 0 => d,
            _ => return Some("--days expects a whole number of days (1 or more)".to_string()),
        },
        None => 30,
    };
    let dry_run = f.take_bool("dry-run");
    if let Err(e) = f.finish(USAGE) {
        return Some(e.to_string());
    }
    let age = Duration::from_secs(days.saturating_mul(86_400));
    let proxy = match crate::proxy::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let audio = match crate::preview::prune_audio(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let wave = match crate::waveform::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let keyframes = match crate::keyframes::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let thumbs = match crate::thumbnails::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let filmstrip = match crate::filmstrip::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let export = match crate::cmd::schedule::prune_export(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    let analysis = match crate::analysis::prune(app.project.path(), age, dry_run) {
        Ok(report) => report,
        Err(e) => return Some(format!("prune failed: {e}")),
    };
    Some(format!(
        "{}; audio: {}; wave: {}; keyframes: {}; thumbs: {}; filmstrip: {}; export: {}; analysis: {}",
        proxy.summary_named(dry_run, "proxy render"),
        audio.summary_named(dry_run, "preview audio"),
        wave.summary_named(dry_run, "waveform"),
        keyframes.summary_named(dry_run, "keyframe list"),
        thumbs.summary_named(dry_run, "thumbnail"),
        filmstrip.summary_named(dry_run, "filmstrip"),
        export.summary_named(dry_run, "export chunk"),
        analysis.summary_named(dry_run, "analysis entry")
    ))
}
