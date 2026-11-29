//! The two fixture caches: media is shared across worktrees, templates are
//! per binary. Cache-building tests use their own roots so they never add keys
//! to or mutate the real home cache; key tests may create the resolved root but
//! add no key.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant, UNIX_EPOCH};

use crate::common::fixtures;
use serde_json::Value;

/// Only the recipe, the ffmpeg/ffprobe versions and the deliberate revision
/// name the media key. The `nile` binary and the project/history formats do
/// not: the encode is pure ffmpeg, so changing the CLI must not re-run it.
#[test]
fn the_media_key_names_the_recipe_and_tools_not_the_binary() {
    let key = fixtures::media_key();
    assert!(
        key.starts_with(&format!("m{}-", fixtures::FIXTURE_REV)),
        "{key}"
    );
    assert_eq!(key, fixtures::media_key(), "the key is deterministic");

    let ffmpeg = fixtures::ffmpeg_version();
    let ffprobe = fixtures::ffprobe_version();
    assert!(!ffmpeg.is_empty() && !ffprobe.is_empty());
    assert_eq!(
        key,
        fixtures::media_key_with(&ffmpeg, &ffprobe),
        "the real key has no other input"
    );

    let base = fixtures::media_key_with_recipe("ffmpeg-a", "ffprobe-a", "recipe one");
    assert_ne!(
        base,
        fixtures::media_key_with_recipe("ffmpeg-a", "ffprobe-a", "recipe two"),
        "a recipe edit moves the key"
    );
    assert_ne!(
        base,
        fixtures::media_key_with_recipe("ffmpeg-b", "ffprobe-a", "recipe one"),
        "an ffmpeg change moves the key"
    );
    assert_ne!(
        base,
        fixtures::media_key_with_recipe("ffmpeg-a", "ffprobe-b", "recipe one"),
        "an ffprobe change moves the key"
    );

    assert_eq!(fixtures::fnv1a(b""), 0xcbf2_9ce4_8422_2325);
    assert_eq!(fixtures::fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
    assert_ne!(fixtures::fnv1a(b"a"), fixtures::fnv1a(b"b"));
}

/// The tool stamp hashes `-buildconf`, so a same-version rebuild with a
/// different encoder/library set invalidates the media.
#[test]
fn the_tool_stamp_sees_a_build_config_change() {
    let one = fixtures::tool_stamp_from("n9.1", "--enable-libx264 --enable-libx265");
    assert!(one.starts_with("n9.1-"), "{one}");
    assert_eq!(
        one,
        fixtures::tool_stamp_from("n9.1", "--enable-libx264 --enable-libx265")
    );
    assert_ne!(
        one,
        fixtures::tool_stamp_from("n9.1", "--disable-libx265"),
        "the same version with another build configuration moves the stamp"
    );
    assert_ne!(
        one,
        fixtures::tool_stamp_from("n10.0", "--enable-libx264 --enable-libx265"),
        "a version change still moves the stamp"
    );
    assert!(
        fixtures::ffmpeg_version().contains('-'),
        "the real stamp carries the buildconf hash"
    );
    assert_eq!(
        fixtures::ffmpeg_version(),
        real_tool_stamp("ffmpeg"),
        "the real ffmpeg stamp is version plus -buildconf"
    );
    assert_eq!(
        fixtures::ffprobe_version(),
        real_tool_stamp("ffprobe"),
        "the real ffprobe stamp is version plus -buildconf"
    );
    let ffmpeg = fixtures::tool_stamp_from("n9.1", "--enable-libx264");
    let ffprobe = fixtures::tool_stamp_from("n9.1", "--enable-libx264");
    assert_ne!(
        fixtures::media_key_with(&ffmpeg, &ffprobe),
        fixtures::media_key_with(
            &fixtures::tool_stamp_from("n9.1", "--disable-libx264"),
            &ffprobe
        ),
        "a buildconf change moves the media key"
    );
}

/// The tool stamp recomputed from the binaries' own `-version`/`-buildconf`:
/// this pins the wiring, not just the synthetic `tool_stamp_from` inputs.
fn real_tool_stamp(tool: &str) -> String {
    let version = Command::new(tool)
        .arg("-version")
        .output()
        .unwrap_or_else(|e| panic!("spawn {tool} -version: {e}"));
    assert!(version.status.success(), "{tool} -version failed");
    let version = String::from_utf8_lossy(&version.stdout);
    let version = version
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(2))
        .unwrap_or_else(|| panic!("no version token in {tool} -version"));

    let buildconf = Command::new(tool)
        .arg("-buildconf")
        .output()
        .unwrap_or_else(|e| panic!("spawn {tool} -buildconf: {e}"));
    assert!(buildconf.status.success(), "{tool} -buildconf failed");
    let buildconf = String::from_utf8_lossy(&buildconf.stdout);

    fixtures::tool_stamp_from(version, buildconf.trim())
}

/// Templates are written by the current `nile`, so the key adds the model
/// versions, the binary stamp and the shared media path to the media key.
#[test]
fn the_template_key_names_media_model_and_binary() {
    let media = fixtures::media_key();
    let media_path = fixtures::media_root()
        .join(format!("{media}.complete"))
        .join("media");
    let stamp = fixtures::current_binary_stamp();
    assert_eq!(
        fixtures::template_key(),
        fixtures::template_key_with(
            &media,
            &media_path,
            nle_core::project::PROJECT_VERSION,
            nle_core::edit::HISTORY_VERSION,
            &stamp,
        ),
        "the real key uses the real media and binary"
    );

    let base = fixtures::template_key_with("m1", Path::new("/media"), 1, 2, "100:1");
    assert!(base.starts_with("t1-h2-m1-"), "{base}");
    assert_ne!(
        base,
        fixtures::template_key_with_recipe("m1", Path::new("/media"), 1, 2, "100:1", "recipe two"),
        "a template recipe edit moves the key"
    );
    assert_ne!(
        base,
        fixtures::template_key_with("m1", Path::new("/media"), 1, 2, "101:1"),
        "a binary size change moves the key"
    );
    assert_ne!(
        base,
        fixtures::template_key_with("m1", Path::new("/media"), 2, 2, "100:1"),
        "a project format bump moves the key"
    );
    assert_ne!(
        base,
        fixtures::template_key_with("m1", Path::new("/media"), 1, 3, "100:1"),
        "a history format bump moves the key"
    );
    assert_ne!(
        base,
        fixtures::template_key_with("m2", Path::new("/media"), 1, 2, "100:1"),
        "new media moves the key"
    );
    assert_ne!(
        base,
        fixtures::template_key_with("m1", Path::new("/other"), 1, 2, "100:1"),
        "a different shared media root moves the key"
    );

    let modified = UNIX_EPOCH + Duration::from_secs(42);
    assert_ne!(
        fixtures::binary_stamp(10, Some(modified)),
        fixtures::binary_stamp(11, Some(modified)),
        "the stamp sees a size change"
    );
    assert_ne!(
        fixtures::binary_stamp(10, Some(modified)),
        fixtures::binary_stamp(10, Some(modified + Duration::from_secs(1))),
        "the stamp sees an mtime change"
    );
}

/// A warm key is reused as-is; a new key builds in its own directory without
/// disturbing the old one.
#[test]
fn a_warm_media_key_is_reused_and_a_new_key_rebuilds() {
    let root = tempfile::tempdir().expect("a media root");
    let first = fixtures::ensure_media_at(root.path(), "changed-one");
    fs::write(first.join("sentinel"), b"keep").expect("a sentinel");
    assert_eq!(
        fixtures::ensure_media_at(root.path(), "changed-one"),
        first,
        "the same key reuses the published directory"
    );
    assert!(first.join("sentinel").exists(), "a warm key is not rebuilt");

    let second = fixtures::ensure_media_at(root.path(), "changed-two");
    assert_ne!(second, first, "a changed key gets its own directory");
    assert!(
        second.join("media/red.mp4").is_file(),
        "the new key is built"
    );
    assert!(
        !second.join("sentinel").exists(),
        "a changed key must not reuse the old artifacts"
    );
    assert!(first.join("sentinel").exists(), "the old key is untouched");
}

/// Cold builds run ffmpeg; warm ones only open the lock and stat the published
/// directory. Printed with `--nocapture` for the benchmark report.
#[test]
fn cold_and_warm_media_builds_are_measured() {
    let root = tempfile::tempdir().expect("a media root");
    let cold_start = Instant::now();
    let cold = fixtures::ensure_media_at(root.path(), "timing-key");
    let cold_time = cold_start.elapsed();
    assert!(cold.join("media/red.mp4").is_file(), "the cold build lands");

    let warm_start = Instant::now();
    let warm = fixtures::ensure_media_at(root.path(), "timing-key");
    let warm_time = warm_start.elapsed();
    assert_eq!(cold, warm, "both calls see the published directory");
    assert!(
        warm_time < cold_time,
        "warm reuse ({warm_time:?}) must beat a cold ffmpeg build ({cold_time:?})"
    );
    println!("fixture media: cold {cold_time:?}, warm {warm_time:?}");
}

/// Two racing builders on one fresh key produce one complete directory and no
/// leftover `*.tmp-*`. The single-flight lock makes the loser wait, then reuse
/// the winner's copy.
#[test]
fn concurrent_media_builders_publish_one_cache() {
    let root = tempfile::tempdir().expect("a media root");
    let barrier = std::sync::Barrier::new(2);
    let (one, two) = std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            barrier.wait();
            fixtures::ensure_media_at(root.path(), "race-key")
        });
        let b = scope.spawn(|| {
            barrier.wait();
            fixtures::ensure_media_at(root.path(), "race-key")
        });
        (
            a.join().expect("builder one"),
            b.join().expect("builder two"),
        )
    });
    assert_eq!(one, two, "both builders see the published directory");
    assert!(one.join("media/red.mp4").is_file());

    let names: Vec<String> = fs::read_dir(root.path())
        .expect("the media root")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into()
        })
        .collect();
    assert!(
        !names.iter().any(|name| name.contains(".tmp-")),
        "no temp survives: {names:?}"
    );
    let dirs = fs::read_dir(root.path())
        .expect("the media root")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.path().is_dir())
        .count();
    assert_eq!(dirs, 1, "one published directory: {names:?}");
    assert!(
        names.iter().any(|name| name == "race-key.complete"),
        "{names:?}"
    );
}

/// A builder that skipped the lock would create its `.tmp-*` directory (and
/// eventually publish) while the test holds `<key>.lock`; the real builder must
/// wait, then build once the lock is released.
#[test]
fn a_media_builder_waits_for_the_single_flight_lock() {
    let root = tempfile::tempdir().expect("a media root");
    let key = "locked-key";
    let lock_path = root.path().join(format!("{key}.lock"));
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&lock_path)
        .expect("the media lock");
    held.lock().expect("hold the media lock");

    let (started_tx, started_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        let builder = scope.spawn(|| {
            started_tx.send(()).expect("signal start");
            let dir = fixtures::ensure_media_at(root.path(), key);
            done_tx.send(dir).expect("send the result");
        });
        started_rx
            .recv_timeout(Duration::from_secs(10))
            .expect("builder started");

        let deadline = Instant::now() + Duration::from_millis(500);
        loop {
            let debris: Vec<String> = fs::read_dir(root.path())
                .expect("the media root")
                .filter_map(|entry| entry.ok())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| name.contains(".tmp-"))
                .collect();
            assert!(
                debris.is_empty(),
                "builder started before taking the lock: {debris:?}"
            );
            let complete = root.path().join(format!("{key}.complete"));
            assert!(
                !complete.exists(),
                "builder published before the lock was released"
            );
            if Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }

        drop(held);
        let dir = done_rx
            .recv_timeout(Duration::from_secs(120))
            .expect("builder published after the lock was released");
        builder.join().expect("builder thread");
        assert!(dir.join("media/red.mp4").is_file());
    });
}

/// A builder that crashed before publishing leaves `*.tmp-<time>-*`; the next
/// run removes it once both its name and its mtime are older than the
/// threshold. A slow build keeps touching its directory, so an old name with a
/// fresh mtime is still live and must survive.
#[test]
fn a_crashed_media_build_is_cleaned_not_used() {
    let root = tempfile::tempdir().expect("a media root");
    let now = fixtures::now_secs();
    let old = now - fixtures::TEMP_TTL_SECS - 60;
    let crashed = root
        .path()
        .join(format!("crashed.tmp-{old}-{}-0", std::process::id()));
    let slow = root
        .path()
        .join(format!("slow.tmp-{old}-{}-1", std::process::id()));
    let live = root
        .path()
        .join(format!("building.tmp-{now}-{}-2", std::process::id()));
    fs::create_dir_all(crashed.join("media")).expect("a crashed build dir");
    fs::write(crashed.join("media/red.mp4"), b"half a file").expect("a partial artifact");
    fs::create_dir_all(&slow).expect("a slow build dir");
    fs::create_dir_all(&live).expect("a live build dir");
    set_modified(&crashed, old);

    fixtures::clean_stale_temps(root.path(), now);

    assert!(!crashed.exists(), "an old name and old mtime is removed");
    assert!(
        slow.exists(),
        "an old name with a fresh mtime is still live"
    );
    assert!(live.exists(), "a recent temp build is left alone");
}

fn set_modified(path: &Path, secs: u64) {
    let time = UNIX_EPOCH + Duration::from_secs(secs);
    fs::File::open(path)
        .expect("open for mtime")
        .set_times(fs::FileTimes::new().set_modified(time))
        .expect("set mtime");
}

/// The shared-root precedence, tested through explicit environment values so
/// a test never mutates the process environment.
#[test]
fn the_media_root_precedence_is_explicit() {
    let target = Path::new("/target/tmp");
    let home = Some(Path::new("/home/me"));
    let var = |name: &str| match name {
        "NILE_FIXTURE_MEDIA_CACHE" => Some(OsString::from("/custom/cache")),
        "XDG_CACHE_HOME" => Some(OsString::from("/xdg")),
        _ => None,
    };
    assert_eq!(
        fixtures::media_root_from(var, home, target),
        PathBuf::from("/custom/cache"),
        "the explicit override wins"
    );

    let var = |name: &str| match name {
        "XDG_CACHE_HOME" => Some(OsString::from("/xdg")),
        _ => None,
    };
    assert_eq!(
        fixtures::media_root_from(var, home, target),
        PathBuf::from("/xdg/nile/fixtures-media"),
        "XDG comes before HOME"
    );

    let none = |_: &str| None;
    assert_eq!(
        fixtures::media_root_from(none, home, target),
        PathBuf::from("/home/me/.cache/nile/fixtures-media"),
        "HOME comes before the target fallback"
    );
    assert_eq!(
        fixtures::media_root_from(none, None, target),
        PathBuf::from("/target/tmp/nile-fixtures-media"),
        "a test-only fallback when no home is known"
    );

    let empty = |name: &str| match name {
        "NILE_FIXTURE_MEDIA_CACHE" => Some(OsString::new()),
        "XDG_CACHE_HOME" => Some(OsString::from("/xdg")),
        _ => None,
    };
    assert_eq!(
        fixtures::media_root_from(empty, home, target),
        PathBuf::from("/xdg/nile/fixtures-media"),
        "an empty override falls through"
    );
}

/// A quoted shared root still lands in the templates as a resolving path: the
/// rewrite goes through serde, not a raw byte replace.
#[test]
fn a_quoted_media_root_resolves_in_templates() {
    let base = tempfile::tempdir().expect("a cache parent");
    let root = base.path().join("quote\"root");
    let media = fixtures::ensure_media_at(&root, "quoted-key").join("media");
    let template_root = base.path().join("templates");
    let dir = fixtures::ensure_template_at(&template_root, "quoted-template", &media);

    let project: Value = serde_json::from_str(
        &fs::read_to_string(dir.join("base_sequence.json")).expect("the template"),
    )
    .expect("template JSON");
    let published = media.canonicalize().expect("the media dir");
    for asset in project["media"].as_array().expect("media") {
        let path = Path::new(asset["path"].as_str().expect("asset path"));
        assert!(
            path.starts_with(&published),
            "{} is not under {}",
            path.display(),
            published.display()
        );
        assert!(path.is_file(), "{} does not resolve", path.display());
    }
}

/// Templates hold JSON only; every asset path points into the shared media
/// cache, never at the template build directory.
#[test]
fn templates_hold_no_media_and_point_at_the_shared_cache() {
    let base = tempfile::tempdir().expect("a cache parent");
    let media =
        fixtures::ensure_media_at(&base.path().join("media-cache"), "media-key").join("media");
    let template_root = base.path().join("templates");
    let dir = fixtures::ensure_template_at(&template_root, "template-key", &media);

    let mut files = Vec::new();
    walk_files(&dir, &mut files);
    for file in &files {
        assert_eq!(
            file.extension().and_then(|ext| ext.to_str()),
            Some("json"),
            "{} is not a template",
            file.display()
        );
        assert_no_temp_prefix(
            &serde_json::from_str(
                &fs::read_to_string(file)
                    .unwrap_or_else(|e| panic!("read {}: {e}", file.display())),
            )
            .unwrap_or_else(|e| panic!("parse {}: {e}", file.display())),
            file,
        );
    }

    let published = media.canonicalize().expect("the media dir");
    for name in ["base_sequence.json", "base_hostile.json"] {
        let project: Value = serde_json::from_str(
            &fs::read_to_string(dir.join(name)).unwrap_or_else(|e| panic!("read {name}: {e}")),
        )
        .unwrap_or_else(|e| panic!("parse {name}: {e}"));
        for asset in project["media"].as_array().expect("media") {
            let path = Path::new(asset["path"].as_str().expect("asset path"));
            assert!(
                path.starts_with(&published),
                "{} in {name} is not under {}",
                path.display(),
                published.display()
            );
            assert!(path.is_file(), "{} does not resolve", path.display());
        }
    }
}

/// A new template key builds beside the old one; the old is reused and never
/// rewritten.
#[test]
fn a_warm_template_key_is_reused_and_a_new_key_rebuilds() {
    let base = tempfile::tempdir().expect("a cache parent");
    let media =
        fixtures::ensure_media_at(&base.path().join("media-cache"), "media-key").join("media");
    let root = base.path().join("templates");
    let first = fixtures::ensure_template_at(&root, "template-one", &media);
    fs::write(first.join("sentinel"), b"keep").expect("a sentinel");
    assert_eq!(
        fixtures::ensure_template_at(&root, "template-one", &media),
        first,
        "the same key reuses the published directory"
    );
    assert!(first.join("sentinel").exists(), "a warm key is not rebuilt");

    let second = fixtures::ensure_template_at(&root, "template-two", &media);
    assert_ne!(second, first);
    assert!(second.join("base_sequence.json").is_file());
    assert!(!second.join("sentinel").exists());
    assert!(first.join("sentinel").exists());
    let names: Vec<String> = fs::read_dir(&root)
        .expect("the template root")
        .map(|entry| {
            entry
                .expect("an entry")
                .file_name()
                .to_string_lossy()
                .into()
        })
        .collect();
    assert!(
        !names.iter().any(|name| name.contains(".tmp-")),
        "no temp survives: {names:?}"
    );
}

/// Cold and warm calls must return the same spelling through a symlinked root
/// (stock macOS `TMPDIR` lives behind `/var` → `/private/var`).
#[cfg(unix)]
#[test]
fn a_symlinked_template_root_returns_one_path() {
    let base = tempfile::tempdir().expect("a cache parent");
    let real = base.path().join("real");
    fs::create_dir_all(&real).expect("the real cache root");
    let real = real.canonicalize().expect("the real cache root");
    let link = base.path().join("link");
    std::os::unix::fs::symlink(&real, &link).expect("a symlinked cache root");

    let media = fixtures::ensure_media_at(&link.join("media-cache"), "symlink-media").join("media");
    let root = link.join("templates");
    let cold = fixtures::ensure_template_at(&root, "symlink-template", &media);
    let warm = fixtures::ensure_template_at(&root, "symlink-template", &media);
    assert_eq!(
        cold, warm,
        "cold and warm template paths agree through a symlinked root"
    );
    assert!(
        cold.starts_with(&real),
        "{} is not under the real root {}",
        cold.display(),
        real.display()
    );
    assert!(cold.join("base_sequence.json").is_file());
}

fn walk_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            walk_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

fn assert_no_temp_prefix(value: &Value, file: &Path) {
    match value {
        Value::String(text) => assert!(
            !text.contains(".tmp-"),
            "{} still contains a build-temp path: {text}",
            file.display()
        ),
        Value::Array(items) => items
            .iter()
            .for_each(|item| assert_no_temp_prefix(item, file)),
        Value::Object(map) => map
            .values()
            .for_each(|item| assert_no_temp_prefix(item, file)),
        _ => {}
    }
}
