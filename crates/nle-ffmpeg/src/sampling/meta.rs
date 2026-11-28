//! Cache entry identity: the source signature, the spec fingerprint and the
//! metadata sidecar that commits an entry.
//!
//! The key hashes the exact `Path` (so a non-UTF-8 name keys exactly) plus the
//! source's size and mtime; metadata must be JSON, so it records the lossy
//! spelling, which is also what the offline scan matches when the source is
//! gone. `SAMPLE_VERSION` is part of the spec fingerprint, so a change in the
//! meaning of a sample makes old entries unreachable rather than wrong.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use nle_core::Seconds;

use super::SAMPLE_VERSION;
use super::spec::{AudioSpec, FrameSpec, rational};

/// The cache key components of a source path. `component` is the canonical
/// spelling when the file exists (stable across symlinks) and `arg` is the
/// lexical absolute path as handed in; an offline lookup matches either.
///
/// The key hashes these `Path`s directly (`Path: Hash`), so a non-UTF-8 name
/// keys exactly. Metadata must be JSON, so it stores the `to_string_lossy()`
/// spelling; only the offline scan loses information for such paths.
pub(super) struct SourceKey {
    pub(super) component: PathBuf,
    arg: PathBuf,
}

impl SourceKey {
    pub(super) fn matches(&self, meta: &SampleMeta) -> bool {
        meta.source == self.component.to_string_lossy().as_ref()
            || meta.source_arg == self.arg.to_string_lossy().as_ref()
    }
}

pub(super) fn source_key(path: &Path) -> SourceKey {
    let arg = absolute_lexical(path);
    let component = std::fs::canonicalize(path).unwrap_or_else(|_| arg.clone());
    SourceKey { component, arg }
}

fn absolute_lexical(path: &Path) -> PathBuf {
    if path.is_absolute() {
        return path.to_path_buf();
    }
    std::env::current_dir()
        .map(|dir| dir.join(path))
        .unwrap_or_else(|_| path.to_path_buf())
}

#[derive(Debug, Clone, Copy)]
pub(super) struct SourceId {
    size: u64,
    mtime_secs: u64,
    mtime_nanos: u32,
}

pub(super) fn source_identity(path: &Path) -> Option<SourceId> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let (mtime_secs, mtime_nanos) = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| (d.as_secs(), d.subsec_nanos()))
        .unwrap_or((0, 0));
    Some(SourceId {
        size: meta.len(),
        mtime_secs,
        mtime_nanos,
    })
}

/// The full cache key: spec + version + canonical source + source identity.
pub(super) fn entry_key(params: u64, source: &Path, id: &SourceId) -> u64 {
    let mut hasher = DefaultHasher::new();
    params.hash(&mut hasher);
    source.hash(&mut hasher);
    id.size.hash(&mut hasher);
    id.mtime_secs.hash(&mut hasher);
    id.mtime_nanos.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn frame_params(spec: &FrameSpec) -> u64 {
    let mut hasher = DefaultHasher::new();
    SAMPLE_VERSION.hash(&mut hasher);
    "frames".hash(&mut hasher);
    spec.mode.hash(&mut hasher);
    spec.width.hash(&mut hasher);
    spec.height.hash(&mut hasher);
    hasher.finish()
}

pub(super) fn audio_params(spec: &AudioSpec) -> u64 {
    let mut hasher = DefaultHasher::new();
    SAMPLE_VERSION.hash(&mut hasher);
    "audio".hash(&mut hasher);
    rational(&mut hasher, spec.start);
    rational(&mut hasher, spec.duration);
    spec.sample_rate.hash(&mut hasher);
    spec.channels.hash(&mut hasher);
    hasher.finish()
}

/// The stable, file-name-safe spelling of a key: 16 lowercase hex digits.
pub(super) fn hex(key: u64) -> String {
    format!("{key:016x}")
}

pub(super) fn entry_paths(root: &Path, entry: u64) -> (PathBuf, PathBuf) {
    let stem = hex(entry);
    (
        root.join(format!("{stem}.raw")),
        root.join(format!("{stem}.json")),
    )
}

/// The metadata sidecar. It carries everything `load_entry` needs to reject a
/// stale or truncated entry, plus the spec fingerprint (`params`) and both
/// source spellings for the offline lookup.
///
/// Public because an out-of-process analyzer reads this file first: it is
/// authoritative for the sample's shape, and its recorded source signature is
/// what a product records for later staleness checks.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct SampleMeta {
    /// The `SAMPLE_VERSION` the entry was written with.
    pub version: u32,
    /// The 16-hex spec fingerprint (see [`crate::sampling::SampleEntry::params`]).
    pub params: String,
    /// The source path as recorded for the offline lookup (lossy UTF-8).
    pub source: String,
    /// The source path as passed to ffmpeg, after local-path normalization.
    pub source_arg: String,
    /// Source file size in bytes; part of the identity check.
    pub source_size: u64,
    /// Source mtime, whole seconds since the epoch.
    pub source_mtime_secs: u64,
    /// Source mtime, nanoseconds past `source_mtime_secs`.
    pub source_mtime_nanos: u32,
    /// The 16-hex entry key.
    pub key: String,
    /// Packed payload length in bytes.
    pub bytes: u64,
    /// What kind of payload this entry holds.
    #[serde(flatten)]
    pub data: SampleData,
}

/// The payload shape recorded in a cache entry's metadata.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum SampleData {
    /// Packed RGB24 frames.
    Frames {
        /// Frame width in pixels.
        width: u32,
        /// Frame height in pixels.
        height: u32,
        /// Number of packed frames.
        frames: u64,
        /// One exact source time per packed frame, in payload order.
        #[serde(with = "nle_core::time::rational_ser::vec")]
        times: Vec<Seconds>,
        /// Source frame numbers for an index request; absent for a grid,
        /// whose frames live on the request's own clock.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        indices: Option<Vec<u64>>,
    },
    /// Interleaved s16le PCM.
    Audio {
        /// Sample rate in Hz.
        sample_rate: u32,
        /// Channel count.
        channels: u16,
        /// Samples per channel.
        samples: u64,
    },
}

impl SampleMeta {
    pub(super) fn new(
        params: u64,
        key: &SourceKey,
        id: &SourceId,
        entry: u64,
        bytes: usize,
        data: SampleData,
    ) -> Self {
        Self {
            version: SAMPLE_VERSION,
            params: hex(params),
            source: key.component.to_string_lossy().into_owned(),
            source_arg: key.arg.to_string_lossy().into_owned(),
            source_size: id.size,
            source_mtime_secs: id.mtime_secs,
            source_mtime_nanos: id.mtime_nanos,
            key: hex(entry),
            bytes: bytes as u64,
            data,
        }
    }
}
