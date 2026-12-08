//! The content-addressed sample cache: hit, miss, store and offline lookup.
//!
//! Entries are `<key:016x>.raw` plus `<key:016x>.json`; the raw file is written
//! first and the metadata last, so the metadata is the commit marker and a
//! crash between the writes leaves an entry that simply misses. A hit is only
//! served when the metadata still describes the key it is filed under and the
//! packed file has the length the metadata claims.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::ffmpeg::{sample_audio, sample_frames};
use super::meta::{
    SampleData, SampleMeta, SourceId, SourceKey, audio_params, entry_key, entry_paths,
    frame_params, hex, source_identity, source_key,
};
use super::packed::{AudioSample, FrameSample};
use super::spec::{AudioSpec, FrameSpec};
use super::{SAMPLE_VERSION, SampleError};

/// The identity and paths of the cache entry a sample came from.
///
/// A sidecar analyzes a packed file, not a stream, so it needs the entry's
/// [`SampleMeta`] and raw path. The `key` is what the analyzer echoes back;
/// the host uses it to check the product was computed from the sample it
/// requested, never from a different cache entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SampleEntry {
    key: String,
    params: String,
    version: u32,
    data: PathBuf,
    meta: PathBuf,
}

impl SampleEntry {
    /// The 16-hex entry key (the `<key>.raw`/`<key>.json` stem).
    pub fn key(&self) -> &str {
        &self.key
    }

    /// The 16-hex spec fingerprint, independent of the source identity.
    pub fn params(&self) -> &str {
        &self.params
    }

    /// The `SAMPLE_VERSION` the entry was written with.
    pub fn version(&self) -> u32 {
        self.version
    }

    /// The packed payload.
    pub fn data_path(&self) -> &Path {
        &self.data
    }

    /// The metadata sidecar (the entry's commit marker).
    pub fn meta_path(&self) -> &Path {
        &self.meta
    }
}

/// A content-addressed store for packed samples. The caller picks the root;
/// `nile-cli` points it at `.nile/<project-id>/cache/analysis` (disposable
/// recomputable data), not `.nile/<project-id>/analysis` (analysis state).
#[derive(Debug, Clone)]
pub struct SampleCache {
    root: PathBuf,
}

impl SampleCache {
    /// A cache rooted at `root`; nothing is read or written until a sample
    /// is requested.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    /// The directory entries are stored under.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Sample `spec`, or load the cached result when the source and spec are
    /// unchanged. A missing source can still be answered from the cache.
    pub fn frames(&self, spec: &FrameSpec) -> Result<FrameSample, SampleError> {
        self.frames_entry(spec).map(|(sample, _)| sample)
    }

    /// [`SampleCache::frames`], plus the identity and paths of the entry it
    /// read (or just wrote). An out-of-process analyzer is handed these paths:
    /// packed bytes never travel on a wire, only paths.
    pub fn frames_entry(
        &self,
        spec: &FrameSpec,
    ) -> Result<(FrameSample, SampleEntry), SampleError> {
        spec.validate()?;
        let params = frame_params(spec);
        let key = source_key(&spec.source);
        if let Some(id) = source_identity(&spec.source) {
            let entry = entry_key(params, &key.component, &id);
            if let Some(sample) = self.load_frames(entry, params, &key, spec) {
                return Ok((sample, self.entry_info(entry, params)));
            }
            let sample = sample_frames(spec)?;
            self.store_frames(entry, params, &key, &id, spec, &sample)?;
            Ok((sample, self.entry_info(entry, params)))
        } else if let Some((entry, sample)) = self.offline_frames(params, &key, spec) {
            Ok((sample, self.entry_info(entry, params)))
        } else {
            Err(SampleError::MissingFile(spec.source.display().to_string()))
        }
    }

    fn entry_info(&self, entry: u64, params: u64) -> SampleEntry {
        let (data, meta) = entry_paths(&self.root, entry);
        SampleEntry {
            key: hex(entry),
            params: hex(params),
            version: SAMPLE_VERSION,
            data,
            meta,
        }
    }

    /// Sample `spec`, or load the cached result. Same invalidation rules as
    /// [`SampleCache::frames`].
    pub fn audio(&self, spec: &AudioSpec) -> Result<AudioSample, SampleError> {
        self.audio_entry(spec).map(|(sample, _)| sample)
    }

    /// [`SampleCache::audio`], plus the identity and paths of the entry it read
    /// (or just wrote), for the same reason [`SampleCache::frames_entry`]
    /// returns them: an out-of-process analyzer is handed paths, not bytes.
    pub fn audio_entry(&self, spec: &AudioSpec) -> Result<(AudioSample, SampleEntry), SampleError> {
        spec.validate()?;
        let params = audio_params(spec);
        let key = source_key(&spec.source);
        if let Some(id) = source_identity(&spec.source) {
            let entry = entry_key(params, &key.component, &id);
            if let Some(sample) = self.load_audio(entry, params, &key, spec) {
                return Ok((sample, self.entry_info(entry, params)));
            }
            let sample = sample_audio(spec)?;
            self.store_audio(entry, params, &key, &id, spec, &sample)?;
            Ok((sample, self.entry_info(entry, params)))
        } else if let Some((entry, sample)) = self.offline_audio(params, &key, spec) {
            Ok((sample, self.entry_info(entry, params)))
        } else {
            Err(SampleError::MissingFile(spec.source.display().to_string()))
        }
    }

    fn load_frames(
        &self,
        entry: u64,
        params: u64,
        key: &SourceKey,
        spec: &FrameSpec,
    ) -> Option<FrameSample> {
        let (meta, raw) = self.load_entry(entry, params, key)?;
        let SampleData::Frames {
            width,
            height,
            frames,
            times,
            indices,
        } = meta.data
        else {
            return None;
        };
        if width != spec.width || height != spec.height || frames == 0 {
            return None;
        }
        // A corrupt/huge metadata count must be a miss, not an overflow.
        let stride = (width as u64).checked_mul(height as u64)?.checked_mul(3)?;
        let expected = frames.checked_mul(stride)?;
        if expected != raw.len() as u64 || meta.bytes != expected {
            return None;
        }
        // The request is authoritative for time: a metadata time list that
        // disagrees with the spec is a corrupt entry, not a usable sample.
        let expected_times = spec.mode.times(frames as usize)?;
        let expected_indices = spec.mode.indices().map(<[u64]>::to_vec);
        // A short index entry (written before the sampler refused one) records
        // the whole request but packs fewer frames. It is not a hit: re-sample
        // so the request gets its typed `ShortIndex` refusal.
        if let Some(all) = spec.mode.indices()
            && frames as usize != all.len()
        {
            return None;
        }
        if times != expected_times || indices != expected_indices {
            return None;
        }
        Some(FrameSample::new(width, height, raw, times, indices))
    }

    fn load_audio(
        &self,
        entry: u64,
        params: u64,
        key: &SourceKey,
        spec: &AudioSpec,
    ) -> Option<AudioSample> {
        let (meta, raw) = self.load_entry(entry, params, key)?;
        let SampleData::Audio {
            sample_rate,
            channels,
            samples,
        } = meta.data
        else {
            return None;
        };
        if sample_rate != spec.sample_rate || channels != spec.channels || samples == 0 {
            return None;
        }
        let unit = (channels as u64).checked_mul(2)?;
        let expected = samples.checked_mul(unit)?;
        if expected != raw.len() as u64 || meta.bytes != expected {
            return None;
        }
        Some(AudioSample::new(sample_rate, channels, raw))
    }

    /// Read one entry, validating that its metadata still describes the key it
    /// is filed under and that the packed file has the length the metadata
    /// claims. Any mismatch is a miss: re-sampling is cheaper than debugging a
    /// truncated buffer.
    fn load_entry(
        &self,
        entry: u64,
        params: u64,
        key: &SourceKey,
    ) -> Option<(SampleMeta, Vec<u8>)> {
        let (raw_path, meta_path) = entry_paths(&self.root, entry);
        let bytes = std::fs::read(&meta_path).ok()?;
        let meta: SampleMeta = serde_json::from_slice(&bytes).ok()?;
        if meta.version != SAMPLE_VERSION
            || meta.params != hex(params)
            || meta.key != hex(entry)
            || !key.matches(&meta)
            || meta.bytes != std::fs::metadata(&raw_path).ok()?.len()
        {
            return None;
        }
        let raw = std::fs::read(&raw_path).ok()?;
        Some((meta, raw))
    }

    /// The cached generations for a source that no longer exists, newest
    /// first. A corrupt newest entry falls through to the one before it.
    fn offline_frames(
        &self,
        params: u64,
        key: &SourceKey,
        spec: &FrameSpec,
    ) -> Option<(u64, FrameSample)> {
        self.find_offline(params, key, |data| {
            matches!(data, SampleData::Frames { .. })
        })
        .into_iter()
        .find_map(|entry| {
            self.load_frames(entry, params, key, spec)
                .map(|sample| (entry, sample))
        })
    }

    fn offline_audio(
        &self,
        params: u64,
        key: &SourceKey,
        spec: &AudioSpec,
    ) -> Option<(u64, AudioSample)> {
        self.find_offline(params, key, |data| matches!(data, SampleData::Audio { .. }))
            .into_iter()
            .find_map(|entry| {
                self.load_audio(entry, params, key, spec)
                    .map(|sample| (entry, sample))
            })
    }

    /// Scan entry metadata for generations matching the spec and the source's
    /// spelling, newest first. This is only used when the source is gone,
    /// because its mtime/size are part of the normal key.
    fn find_offline(
        &self,
        params: u64,
        key: &SourceKey,
        kind: impl Fn(&SampleData) -> bool,
    ) -> Vec<u64> {
        let wanted = hex(params);
        let mut found: Vec<(u64, u64, u32)> = Vec::new();
        let Ok(entries) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        for dir_entry in entries.flatten() {
            let name = dir_entry.file_name();
            let Some(name) = name.to_str() else {
                continue;
            };
            let Some(stem) = name.strip_suffix(".json") else {
                continue;
            };
            if stem.len() != 16 {
                continue;
            }
            let Ok(entry) = u64::from_str_radix(stem, 16) else {
                continue;
            };
            let Ok(bytes) = std::fs::read(dir_entry.path()) else {
                continue;
            };
            let Ok(meta) = serde_json::from_slice::<SampleMeta>(&bytes) else {
                continue;
            };
            if meta.version != SAMPLE_VERSION
                || meta.params != wanted
                || meta.key != stem
                || !key.matches(&meta)
                || !kind(&meta.data)
            {
                continue;
            }
            found.push((entry, meta.source_mtime_secs, meta.source_mtime_nanos));
        }
        // Newest source mtime first. Entries with the same mtime have no
        // defined winner (the hash order is arbitrary): an offline lookup
        // cannot reconstruct which write came last when the source is gone.
        found.sort_by_key(|(entry, secs, nanos)| std::cmp::Reverse((*secs, *nanos, *entry)));
        found.into_iter().map(|(entry, _, _)| entry).collect()
    }

    fn store_frames(
        &self,
        entry: u64,
        params: u64,
        key: &SourceKey,
        id: &SourceId,
        spec: &FrameSpec,
        sample: &FrameSample,
    ) -> Result<(), SampleError> {
        let meta = SampleMeta::new(
            params,
            key,
            id,
            entry,
            sample.rgb().len(),
            SampleData::Frames {
                width: spec.width,
                height: spec.height,
                frames: sample.frame_count() as u64,
                times: sample.times().to_vec(),
                indices: sample.indices().map(<[u64]>::to_vec),
            },
        );
        self.store_entry(entry, &meta, sample.rgb())
    }

    fn store_audio(
        &self,
        entry: u64,
        params: u64,
        key: &SourceKey,
        id: &SourceId,
        spec: &AudioSpec,
        sample: &AudioSample,
    ) -> Result<(), SampleError> {
        let meta = SampleMeta::new(
            params,
            key,
            id,
            entry,
            sample.pcm().len(),
            SampleData::Audio {
                sample_rate: spec.sample_rate,
                channels: spec.channels,
                samples: sample.samples() as u64,
            },
        );
        self.store_entry(entry, &meta, sample.pcm())
    }

    /// Raw first, metadata last: metadata is the commit marker, so a crash
    /// between the writes leaves an entry that simply misses.
    fn store_entry(&self, entry: u64, meta: &SampleMeta, raw: &[u8]) -> Result<(), SampleError> {
        let stem = hex(entry);
        write_atomic(&self.root, &format!("{stem}.raw"), raw)?;
        let json = serde_json::to_vec(meta).map_err(|e| SampleError::CacheEncode(e.to_string()))?;
        write_atomic(&self.root, &format!("{stem}.json"), &json)
    }
}

/// A process-local uniquifier for temp names. The pid separates processes;
/// the sequence separates threads and successive writes in this one.
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// `<key>.tmp-<pid>-<seq>.<ext>` — the spelling `proxy::is_entry_name` knows,
/// so a crashed write is swept with the other cache entries.
pub(super) fn tmp_name(name: &str) -> String {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name, "tmp"));
    format!("{stem}.tmp-{}-{seq}.{ext}", std::process::id())
}

/// Write `name` under `dir` through a sibling temp file, fsync it, rename it
/// into place, then fsync the directory (best effort on Unix).
///
/// The rename is atomic, so a reader sees the old entry or the complete new
/// one — never a short file under the final name. A crash before the rename
/// leaves a `<key>.tmp-…` file that prune can identify and remove; the
/// metadata file is written after the raw one and acts as the commit marker.
fn write_atomic(dir: &Path, name: &str, bytes: &[u8]) -> Result<(), SampleError> {
    std::fs::create_dir_all(dir).map_err(|e| SampleError::CacheIo {
        path: dir.to_path_buf(),
        error: e,
    })?;
    let target = dir.join(name);
    let mut attempts = 0;
    let (tmp, mut file) = loop {
        let path = dir.join(tmp_name(name));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
        {
            Ok(file) => break (path, file),
            // A stale temp from an earlier process with the same pid: next seq.
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && attempts < 16 => {
                attempts += 1;
            }
            Err(error) => {
                return Err(SampleError::CacheIo { path, error });
            }
        }
    };
    if let Err(error) = file.write_all(bytes).and_then(|()| file.sync_all()) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SampleError::CacheIo { path: tmp, error });
    }
    drop(file);
    if let Err(error) = std::fs::rename(&tmp, &target) {
        let _ = std::fs::remove_file(&tmp);
        return Err(SampleError::CacheIo {
            path: target,
            error,
        });
    }
    // The rename is only durable once the directory is synced; on platforms
    // where a directory can't be opened this is skipped (the file is synced).
    #[cfg(unix)]
    if let Ok(dir_file) = std::fs::File::open(dir) {
        let _ = dir_file.sync_all();
    }
    Ok(())
}
