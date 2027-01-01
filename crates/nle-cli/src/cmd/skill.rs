//! `nile skill`: print or install the operator skill embedded in this binary.
//!
//! The canonical source is `skill/nile/` in the repository. `include_str!`
//! embeds it at build time, so an installed skill always matches the installed
//! `nile` (its commands and format versions) rather than drifting separately.

use std::io::Write as _;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::cli::SkillCmd;

/// Directory name (and skill id) under the host's `skills/` root.
pub(crate) const SKILL_NAME: &str = "nile";

/// Every bundled file, relative to the installed skill directory.
///
/// `SKILL.md` must come first so `print` and ordering stay obvious. A test
/// compares this table against `skill/nile/` on disk so a new reference file
/// cannot be forgotten here.
pub(crate) const FILES: &[(&str, &str)] = &[
    ("SKILL.md", include_str!("../../../../skill/nile/SKILL.md")),
    (
        "references/workflow.md",
        include_str!("../../../../skill/nile/references/workflow.md"),
    ),
    (
        "references/rules.md",
        include_str!("../../../../skill/nile/references/rules.md"),
    ),
    (
        "references/errors.md",
        include_str!("../../../../skill/nile/references/errors.md"),
    ),
];

/// Default host skill directory: OpenCode's native global layer.
pub(crate) fn default_install_dir() -> Result<PathBuf> {
    // Per the XDG spec a relative XDG_CONFIG_HOME is invalid: ignore it and
    // fall back to ~/.config instead of writing under the caller's cwd.
    if let Some(xdg) = std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(xdg);
        if path.is_absolute() {
            return Ok(path.join("opencode").join("skills").join(SKILL_NAME));
        }
    }
    let home = std::env::var_os("HOME").filter(|v| !v.is_empty()).context(
        "cannot locate the OpenCode skill directory: set XDG_CONFIG_HOME or HOME, or pass --dir",
    )?;
    Ok(PathBuf::from(home)
        .join(".config")
        .join("opencode")
        .join("skills")
        .join(SKILL_NAME))
}

/// Chmod may be unsupported on exFAT/FAT/SMB mounts; keep the install working
/// there instead of failing on a permission change the filesystem cannot do.
#[cfg(unix)]
fn tolerate_chmod(result: std::io::Result<()>, path: &Path) -> Result<()> {
    match result {
        Ok(()) => Ok(()),
        Err(error)
            if matches!(
                error.kind(),
                std::io::ErrorKind::Unsupported | std::io::ErrorKind::PermissionDenied
            ) =>
        {
            Ok(())
        }
        Err(error) => {
            Err(error).with_context(|| format!("setting permissions on {}", path.display()))
        }
    }
}

/// Write one bundled file through a sibling temp file and rename, creating
/// parents. Re-running replaces the file atomically and is idempotent.
fn install_file(root: &Path, relative: &str, content: &str) -> Result<()> {
    let path = root.join(relative);
    let parent = path
        .parent()
        .with_context(|| format!("{} has no parent directory", path.display()))?;
    std::fs::create_dir_all(parent).with_context(|| format!("creating {}", parent.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(parent)
        .with_context(|| format!("creating a temp file beside {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        // NamedTempFile is 0600; installed skill files are ordinary readable
        // docs (0644 like the repository copies), even for a shared --dir.
        // Filesystems without POSIX permissions may refuse chmod; that is
        // best-effort like the state directory (`create_private_dir`).
        tolerate_chmod(
            tmp.as_file()
                .set_permissions(std::fs::Permissions::from_mode(0o644)),
            &path,
        )?;
    }
    tmp.write_all(content.as_bytes())
        .with_context(|| format!("writing {}", path.display()))?;
    tmp.persist(&path)
        .map_err(|e| e.error)
        .with_context(|| format!("installing {}", path.display()))?;
    Ok(())
}

pub(crate) fn cmd_skill(action: &SkillCmd) -> Result<()> {
    match action {
        SkillCmd::Print => {
            let (_, skill) = FILES.first().context("bundled skill is empty")?;
            let mut stdout = std::io::stdout().lock();
            // A closed consumer (piped to head) is fine, like `say!`.
            let _ = stdout.write_all(skill.as_bytes());
            let _ = stdout.flush();
            Ok(())
        }
        SkillCmd::Install { dir } => {
            let root = match dir {
                Some(dir) => dir.clone(),
                None => default_install_dir()?,
            };
            std::fs::create_dir_all(&root)
                .with_context(|| format!("creating {}", root.display()))?;
            for (relative, content) in FILES {
                install_file(&root, relative, content)?;
            }
            crate::say!(
                "installed the nile skill to {} ({} files)",
                root.display(),
                FILES.len()
            );
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn disk_files() -> BTreeMap<String, String> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../skill/nile");
        let mut out = BTreeMap::new();
        fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<String, String>) {
            for entry in std::fs::read_dir(dir).expect("read skill directory") {
                let entry = entry.expect("skill dir entry");
                let path = entry.path();
                if path.is_dir() {
                    walk(root, &path, out);
                } else {
                    let relative = path
                        .strip_prefix(root)
                        .expect("skill path under root")
                        .to_string_lossy()
                        .replace('\\', "/");
                    let text = std::fs::read_to_string(&path).expect("read skill file");
                    out.insert(relative, text);
                }
            }
        }
        walk(&root, &root, &mut out);
        out
    }

    #[test]
    fn embedded_files_match_the_repository_skill() {
        let disk = disk_files();
        let embedded: BTreeMap<String, String> = FILES
            .iter()
            .map(|(name, body)| ((*name).to_string(), (*body).to_string()))
            .collect();
        assert_eq!(
            embedded.keys().collect::<Vec<_>>(),
            disk.keys().collect::<Vec<_>>(),
            "FILES in cmd/skill.rs must list every file under skill/nile/"
        );
        for (name, body) in &disk {
            assert_eq!(
                &embedded[name], body,
                "{name}: embedded skill text differs from disk"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn chmod_failures_on_non_posix_filesystems_are_tolerated() {
        let path = Path::new("/tmp/skill");
        for kind in [
            std::io::ErrorKind::Unsupported,
            std::io::ErrorKind::PermissionDenied,
        ] {
            tolerate_chmod(Err(std::io::Error::new(kind, "no chmod")), path)
                .unwrap_or_else(|e| panic!("{kind:?} must be tolerated: {e}"));
        }
        let other = tolerate_chmod(
            Err(std::io::Error::new(
                std::io::ErrorKind::StorageFull,
                "disk full",
            )),
            path,
        )
        .expect_err("real errors still propagate");
        assert!(format!("{other:#}").contains("disk full"), "{other:#}");
    }

    #[test]
    fn skill_md_is_first_and_has_frontmatter() {
        let (first, body) = FILES[0];
        assert_eq!(first, "SKILL.md");
        assert!(body.starts_with("---\n"), "SKILL.md needs YAML frontmatter");
        assert!(body.contains("\nname: nile\n"), "frontmatter name");
        assert!(body.contains("\ndescription: "), "frontmatter description");
    }
}
