//! Content-addressed artifact files in the expert's workspace.
//!
//! An [`ArtifactRef`] names a file relative to the workspace; the store owns
//! the path checks, the atomic write and the stable FNV fingerprint. The
//! intent store only validates that the path stays relative — it never reads
//! the bytes — so the kit produces both halves together.

use std::path::{Path, PathBuf};

use nle_core::ArtifactRef;

use crate::store::{
    StoreError, atomic_write, ensure_plain_dir, fingerprint, normalize_relative, safe_read,
};

/// A directory of expert-produced files, rooted at the workspace.
#[derive(Debug, Clone)]
pub struct ArtifactStore {
    root: PathBuf,
}

impl ArtifactStore {
    /// Open (creating if needed) an artifact store at `workspace`. A leaf
    /// symlink or an ancestor link that escapes its parent is refused before
    /// anything is created; a contained system ancestor (for example
    /// `/var -> private/var`) is allowed.
    pub fn open(workspace: impl AsRef<Path>) -> Result<Self, StoreError> {
        Ok(Self {
            root: ensure_plain_dir(workspace.as_ref())?,
        })
    }

    /// The canonical workspace root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Write `bytes` at `path` and return the manifest reference.
    ///
    /// `path` is relative to the workspace and must not be absolute or walk
    /// out with `..`. A symlinked directory or existing symlink target is
    /// refused. The write is a temp file in the same directory followed by a
    /// rename, so a reader never sees a partial artifact.
    pub fn put(
        &self,
        name: impl Into<String>,
        path: impl AsRef<Path>,
        bytes: &[u8],
    ) -> Result<ArtifactRef, StoreError> {
        let relative = normalize_relative(path.as_ref())?;
        atomic_write(&self.root, &relative, bytes)?;
        Ok(ArtifactRef {
            name: name.into(),
            path: relative.to_string_lossy().into_owned(),
            bytes: bytes.len() as u64,
            hash: fingerprint(bytes),
        })
    }

    /// Read an artifact after the same path and symlink checks.
    pub fn read(&self, path: impl AsRef<Path>) -> Result<Vec<u8>, StoreError> {
        safe_read(&self.root, path.as_ref())
    }

    /// Re-read `artifact` and confirm its size and fingerprint still match.
    pub fn verify(&self, artifact: &ArtifactRef) -> Result<bool, StoreError> {
        let bytes = self.read(&artifact.path)?;
        Ok(bytes.len() as u64 == artifact.bytes && fingerprint(&bytes) == artifact.hash)
    }
}
