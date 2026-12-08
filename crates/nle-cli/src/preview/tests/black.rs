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
