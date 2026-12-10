use super::*;
use std::path::Path;

#[test]
fn black_files_live_in_the_project_state() {
    let dir = black_cache_dir(Path::new("video/nile.json"));
    assert_eq!(dir.file_name(), Some(std::ffi::OsStr::new("black")));
    assert_eq!(
        dir.parent().and_then(Path::file_name),
        Some(std::ffi::OsStr::new("cache"))
    );
    let state = dir.parent().unwrap().parent().unwrap();
    assert_eq!(state, Path::new("video/.nile/project-nile.json"));
}

#[test]
fn the_black_file_name_carries_its_length() {
    let dir = tempfile::tempdir().unwrap();
    let path = ensure_black_file(
        320,
        240,
        &Seconds::new(30, 1),
        &dir.path().join("nile.json"),
    )
    .expect("black file");
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    assert!(
        name.ends_with(&format!("_{BLACK_FILE_SECS}.mp4")),
        "a changed BLACK_FILE_SECS must not reuse an old-length file: {name}"
    );
    assert!(path.is_file());
}
