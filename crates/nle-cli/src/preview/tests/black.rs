use super::*;
use std::path::{Path, PathBuf};

#[test]
fn black_files_live_in_the_project_state() {
    assert_eq!(
        black_cache_dir(Path::new("video/nile.json")),
        PathBuf::from("video/.nile/nile/cache/black")
    );
}
