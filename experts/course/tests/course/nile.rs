//! Locate or build the workspace `nile` binary for package-level tests.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

fn build_nile_if_missing() -> PathBuf {
    static BIN: OnceLock<PathBuf> = OnceLock::new();
    BIN.get_or_init(|| {
        if let Some(bin) = std::env::var_os("NILE_BIN") {
            return PathBuf::from(bin);
        }
        let sibling = Path::new(env!("CARGO_BIN_EXE_course"))
            .parent()
            .expect("test binary has a parent")
            .join("nile");
        if sibling.is_file() {
            return sibling;
        }
        // Package-level tests stay self-contained: build the workspace `nile`
        // binary when only this package was built, then use Cargo's reported
        // artifact path (or the sibling in the common same-target case).
        let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let output = Command::new(cargo)
            .current_dir(&workspace)
            .args([
                "build",
                "--locked",
                "-p",
                "nile",
                "--bin",
                "nile",
                "--message-format=json",
            ])
            .output()
            .expect("run cargo build -p nile");
        assert!(
            output.status.success(),
            "building the workspace nile binary for package tests failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let artifact = String::from_utf8_lossy(&output.stdout)
            .lines()
            .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
            .filter(|message| {
                message["reason"] == "compiler-artifact" && message["target"]["name"] == "nile"
            })
            .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
            .next_back();
        if let Some(path) = artifact
            && path.is_file()
        {
            return path;
        }
        assert!(
            sibling.is_file(),
            "package tests could not locate the built nile binary ({}); set NILE_BIN",
            sibling.display()
        );
        sibling
    })
    .clone()
}
pub fn nile_bin() -> PathBuf {
    build_nile_if_missing()
}
