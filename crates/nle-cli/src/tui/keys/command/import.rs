//! Importing media and building a project from EDL/OTIO files.

use std::path::PathBuf;

use nle_core::action;

use super::super::super::App;
use super::super::super::jobs::{start_import, start_job};
use super::flags::{flag_usize, split_paths};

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
