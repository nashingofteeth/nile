//! The project templates: per-binary, because the current `nile` writes them.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use nle_core::edit::HISTORY_VERSION;
use nle_core::project::PROJECT_VERSION;

use super::{
    clean_stale_temps, fnv1a, media_dir, media_key, media_root, now_secs, publish_path,
    relocate_json, touch_root, unique_temp,
};

/// The template recipe itself, hashed into the key: any edit to these commands
/// invalidates every template built by an older copy of them.
const TEMPLATE_RECIPE: &str = include_str!("template.rs");

/// `$CARGO_TARGET_TMPDIR/nle-fixtures`, the parent of every per-binary key.
pub fn template_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join("nle-fixtures");
        fs::create_dir_all(&root).expect("the fixture template cache root");
        root
    })
}

/// The template key for the shared media this process resolved and the current
/// binary. The media *path* is hashed too: the templates store absolute asset
/// paths, so a different shared root must not reuse them.
pub fn template_key() -> String {
    static KEY: OnceLock<String> = OnceLock::new();
    KEY.get_or_init(|| {
        let media = media_key();
        let media_path = media_root().join(format!("{media}.complete")).join("media");
        template_key_with(
            &media,
            &media_path,
            PROJECT_VERSION,
            HISTORY_VERSION,
            &current_binary_stamp(),
        )
    })
    .clone()
}

/// The template key for explicit inputs; [`template_key`] supplies the real
/// ones. The media key already names ffmpeg/ffprobe, so a tool change rebuilds
/// the templates through it; the project/history formats and the binary stamp
/// are the template-only inputs.
pub fn template_key_with(
    media: &str,
    media_path: &Path,
    project: u32,
    history: u32,
    binary: &str,
) -> String {
    template_key_with_recipe(media, media_path, project, history, binary, TEMPLATE_RECIPE)
}

/// The template key for an explicit recipe; [`template_key_with`] supplies the
/// real one. Any edit to the template commands moves the key.
pub fn template_key_with_recipe(
    media: &str,
    media_path: &Path,
    project: u32,
    history: u32,
    binary: &str,
    recipe: &str,
) -> String {
    let text = format!(
        "media={media}\nmedia-path={}\nproject={project}\nhistory={history}\n\
         nile-binary={binary}\n{recipe}",
        media_path.display()
    );
    let digest = fnv1a(text.as_bytes());
    format!("t{project}-h{history}-{media}-{digest:016x}")
}

/// The templates' directory for the current recipe and binary.
pub fn cache_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(|| ensure_template_at(template_root(), &template_key(), media_dir()))
}

/// red 0–2, green 2–4, blue 4–6 (the result assertions' sequence).
pub fn sequence_template() -> &'static Path {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE.get_or_init(|| cache_dir().join("base_sequence.json"))
}

/// red 0–3, gap 3–4, blue 4–7, playhead 1.5 (the hostile battery's base).
pub fn hostile_template() -> &'static Path {
    static TEMPLATE: OnceLock<PathBuf> = OnceLock::new();
    TEMPLATE.get_or_init(|| cache_dir().join("base_hostile.json"))
}

/// Ensure `root/key` holds both templates, built against `media` (the shared
/// base-media directory) and published with one `rename`.
pub fn ensure_template_at(root: &Path, key: &str, media: &Path) -> PathBuf {
    fs::create_dir_all(root)
        .unwrap_or_else(|e| panic!("create fixture template root {}: {e}", root.display()));
    let now = now_secs();
    clean_stale_temps(root, now);

    let target = root.join(key);
    if target.is_dir() {
        return publish_path(target);
    }

    let temp = unique_temp(root, key, now);
    build_templates(&temp, media);
    touch_root(&temp);
    // The templates reference shared media, so this normally rewrites nothing;
    // a winner's already-published copy is complete either way.
    let built = temp.canonicalize().unwrap_or_else(|_| temp.clone());
    let published = root
        .canonicalize()
        .map_or_else(|_| target.clone(), |root| root.join(key));
    relocate_json(&temp, &built, &published);
    match fs::rename(&temp, &target) {
        Ok(()) => publish_path(target),
        Err(_) if target.is_dir() => {
            let _ = fs::remove_dir_all(&temp);
            publish_path(target)
        }
        Err(e) => panic!("publish fixture templates {}: {e}", target.display()),
    }
}

/// A `nile` binary's identity cheaply: size plus mtime, never its 15 MB body.
/// The templates are produced by this binary, so a CLI change must change the
/// key.
pub fn binary_stamp(len: u64, modified: Option<SystemTime>) -> String {
    let modified = modified
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |elapsed| elapsed.as_nanos());
    format!("{len}:{modified}")
}

/// The real `nile` binary's stamp, read from `CARGO_BIN_EXE_nile`.
pub fn current_binary_stamp() -> String {
    let path = Path::new(env!("CARGO_BIN_EXE_nile"));
    fs::metadata(path).map_or_else(
        |_| "missing".to_string(),
        |meta| binary_stamp(meta.len(), meta.modified().ok()),
    )
}

/// Generate both templates in `dir`, importing the shared media by absolute
/// path so `nile` canonicalizes to the shared cache, never to this build dir.
fn build_templates(dir: &Path, media: &Path) {
    build_sequence(dir, media);
    build_hostile(dir, media);
}

fn build_sequence(dir: &Path, media: &Path) {
    let project = dir.join("base_sequence.json");
    let red = media.join("red.mp4");
    let green = media.join("green.mp4");
    let blue = media.join("blue.mp4");
    cli(dir, &project, &["init", "--force"]);
    cli(
        dir,
        &project,
        &["import", path_arg(&red), path_arg(&green), path_arg(&blue)],
    );
    cli(
        dir,
        &project,
        &["add", path_arg(&red), "--in", "0", "--out", "2"],
    );
    cli(
        dir,
        &project,
        &[
            "add",
            path_arg(&green),
            "--at",
            "2",
            "--in",
            "0",
            "--out",
            "2",
        ],
    );
    cli(
        dir,
        &project,
        &[
            "add",
            path_arg(&blue),
            "--at",
            "4",
            "--in",
            "0",
            "--out",
            "2",
        ],
    );
}

fn build_hostile(dir: &Path, media: &Path) {
    let project = dir.join("base_hostile.json");
    let red = media.join("red.mp4");
    let blue = media.join("blue.mp4");
    cli(dir, &project, &["init", "--force"]);
    cli(dir, &project, &["import", path_arg(&red), path_arg(&blue)]);
    cli(
        dir,
        &project,
        &["add", path_arg(&red), "--in", "0", "--out", "3"],
    );
    cli(
        dir,
        &project,
        &[
            "add",
            path_arg(&blue),
            "--at",
            "4",
            "--in",
            "0",
            "--out",
            "3",
        ],
    );
    cli(dir, &project, &["seek", "1.5"]);
}

fn path_arg(path: &Path) -> &str {
    path.to_str().expect("a UTF-8 fixture path")
}

/// `nile` on one project, for building the templates (no sandbox yet).
fn cli(dir: &Path, project: &Path, args: &[&str]) {
    let out = Command::new(env!("CARGO_BIN_EXE_nile"))
        .current_dir(dir)
        .arg("--project")
        .arg(project)
        .args(args)
        .output()
        .expect("spawn nile");
    assert!(
        out.status.success(),
        "template setup nile {args:?}:\n{}",
        super::super::merged(&out)
    );
}
