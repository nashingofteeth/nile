//! The chunk cache: the render key and the cache prune.

use super::*;

use super::planner::Chunk;
use super::run::chunk_inputs;

const EXPORT_CACHE_VERSION: u64 = 3;


pub(super) fn chunk_hash(project: &Project, spec: &ExportSpec, chunk: &Chunk) -> u64 {
    let mut h = DefaultHasher::new();
    EXPORT_CACHE_VERSION.hash(&mut h);
    // Hash only the active sequence: the render reads nothing else, and the
    // playhead is session state (the TUI rewrites it on every seek). Keying
    // by the whole project would let a move or edit in another sequence
    // invalidate these chunks.
    let mut sequence = project.active_sequence().clone();
    // Chunks are always rendered without audio post (the final mux applies it
    // once), so changing loudness/fades must not invalidate them.
    chunk_inputs(&mut sequence);
    project.active_id().hash(&mut h);
    serde_json::to_vec(&sequence)
        .unwrap_or_default()
        .hash(&mut h);
    // Project JSON has paths, not source content. Include size/mtime so a
    // replaced source invalidates its chunks too.
    for asset in &project.media {
        asset.path.hash(&mut h);
        if let Ok(meta) = fs::metadata(&asset.path) {
            meta.len().hash(&mut h);
            if let Ok(modified) = meta.modified()
                && let Ok(since) = modified.duration_since(std::time::UNIX_EPOCH)
            {
                since.as_secs().hash(&mut h);
                since.subsec_nanos().hash(&mut h);
            }
        }
    }
    format!("{:?}", spec.encoder).hash(&mut h);
    spec.crf.hash(&mut h);
    spec.preset.hash(&mut h);
    spec.bitrate.hash(&mut h);
    format!("{:?}", spec.audio).hash(&mut h);
    for value in [chunk.a, chunk.b, chunk.pre, chunk.post] {
        value.numer().hash(&mut h);
        value.denom().hash(&mut h);
    }
    h.finish()
}

/// Prune this project's completed chunk cache. The same narrow entry-name
/// rules as the proxy cache apply (only `<hash>.mkv`, `<hash>.mp4` and
/// crashed temps).
pub(crate) fn prune_export(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<PruneReport> {
    let dir = state::cache_dir(project_path).join("export");
    proxy::prune_at(&dir, max_age, SystemTime::now(), dry_run).context("prune export chunks")
}
