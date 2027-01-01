//! `nile skill print|install`: the bundled operator skill needs no project,
//! writes the exact repository files, installs to an explicit or default host
//! directory, and stays idempotent.

use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn run(args: &[&str], cwd: &Path, envs: &[(&str, Option<&Path>)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_nile"));
    cmd.args(args).current_dir(cwd);
    for (key, value) in envs {
        match value {
            Some(value) => cmd.env(key, value),
            None => cmd.env_remove(key),
        };
    }
    cmd.output().expect("spawn nile")
}

fn stdout_ok(out: Output) -> String {
    assert!(
        out.status.success(),
        "nile failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).expect("stdout UTF-8")
}

fn skill_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skill/nile")
}

fn disk_files() -> Vec<(String, String)> {
    let root = skill_root();
    let mut out = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).expect("read skill dir") {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .expect("under skill root")
                    .to_string_lossy()
                    .replace('\\', "/");
                out.push((relative, std::fs::read_to_string(&path).expect("read")));
            }
        }
    }
    walk(&root, &root, &mut out);
    out.sort();
    out
}

fn assert_installed(root: &Path, files: &[(String, String)]) {
    for (relative, body) in files {
        let path = root.join(relative);
        let got = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("missing {}: {e}", path.display()));
        assert_eq!(&got, body, "{} differs", path.display());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o644, "{} mode", path.display());
        }
    }
}

#[test]
fn print_emits_skill_md_without_a_project() {
    let dir = tempfile::tempdir().unwrap();
    let out = stdout_ok(run(&["skill", "print"], dir.path(), &[]));
    let expected = std::fs::read_to_string(skill_root().join("SKILL.md")).unwrap();
    assert_eq!(out, expected);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn install_dir_writes_every_file_and_is_idempotent() {
    let dir = tempfile::tempdir().unwrap();
    let target = dir.path().join("nested/skills/nile");
    let files = disk_files();
    assert!(files.len() >= 4, "expected SKILL.md + references");
    let target_str = target.to_str().unwrap();

    for _ in 0..2 {
        stdout_ok(run(
            &["skill", "install", "--dir", target_str],
            dir.path(),
            &[],
        ));
        assert_installed(&target, &files);
    }
    // No project or cache files are created beside the working directory.
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}

#[test]
fn install_defaults_to_opencode_global_dir() {
    let dir = tempfile::tempdir().unwrap();
    let files = disk_files();

    let xdg = dir.path().join("xdg");
    stdout_ok(run(
        &["skill", "install"],
        dir.path(),
        &[("XDG_CONFIG_HOME", Some(&xdg))],
    ));
    assert_installed(&xdg.join("opencode/skills/nile"), &files);

    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    stdout_ok(run(
        &["skill", "install"],
        dir.path(),
        &[("XDG_CONFIG_HOME", None), ("HOME", Some(&home))],
    ));
    assert_installed(&home.join(".config/opencode/skills/nile"), &files);
}

#[test]
fn skill_refuses_project_flag() {
    let dir = tempfile::tempdir().unwrap();
    let out = run(
        &["--project", "nile.json", "skill", "print"],
        dir.path(),
        &[],
    );
    assert!(!out.status.success());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(stderr.contains("--project is not used"), "{stderr}");
}

#[test]
fn install_ignores_relative_xdg_config_home() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    std::fs::create_dir_all(&home).unwrap();
    stdout_ok(run(
        &["skill", "install"],
        dir.path(),
        &[
            ("XDG_CONFIG_HOME", Some(Path::new("relative"))),
            ("HOME", Some(&home)),
        ],
    ));
    let files = disk_files();
    assert_installed(&home.join(".config/opencode/skills/nile"), &files);
    assert!(
        !dir.path().join("relative").exists(),
        "relative XDG_CONFIG_HOME must be ignored, not written under cwd"
    );
}
