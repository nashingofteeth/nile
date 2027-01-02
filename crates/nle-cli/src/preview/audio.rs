use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use nle_core::timeline::{Segment as TimelineSegment, TransitionSource};
use nle_core::{Project, Seconds};

use super::{PreviewError, Segment, assemble_edl, ensure_black_file};

/// The cache directory for continuous preview audio masters.
pub fn preview_audio_cache_dir(project_path: &Path) -> PathBuf {
    nle_store::state::cache_dir(project_path).join("audio")
}

/// Prune this project's continuous preview audio masters.
pub fn prune_audio(
    project_path: &Path,
    max_age: Duration,
    dry_run: bool,
) -> Result<crate::proxy::PruneReport, crate::proxy::ProxyError> {
    crate::proxy::prune_at(
        &preview_audio_cache_dir(project_path),
        max_age,
        SystemTime::now(),
        dry_run,
    )
}

/// The monitor's continuous audio master for the whole timeline. It is
/// keyed by the audio-relevant timeline content (ignoring clip ids and raw
/// split boundaries), rendered once into the audio cache, and reused across
/// preview reloads.
pub(super) fn ensure_audio_master(
    project: &Project,
    project_path: &Path,
) -> Result<Option<PathBuf>, PreviewError> {
    // Flatten before hashing/rendering so child audio tracks mix into the
    // continuous master and the key includes child dependencies. Invalid
    // nested refs surface typed instead of a stale or silent master.
    let flat = crate::proxy::flatten_active(project)?;
    if !flat.media.iter().any(|a| a.probe.has_audio()) {
        return Ok(None);
    }
    let dir = preview_audio_cache_dir(project_path);
    if std::fs::create_dir_all(&dir).is_err() {
        return Ok(None);
    }
    let hash = audio_hash_view(project, &flat, AUDIO_PREVIEW_VERSION);
    let path = dir.join(format!("{hash:016x}.m4a"));
    if std::fs::metadata(&path).is_ok_and(|m| m.len() > 0) {
        return Ok(Some(path));
    }
    let Some(temp) = tempfile::Builder::new()
        .prefix(&format!("{hash:016x}.tmp-"))
        .suffix(".m4a")
        .tempfile_in(&dir)
        .ok()
    else {
        return Ok(None);
    };
    if let Err(e) = nle_ffmpeg::export_audio_quiet(&flat, temp.path()) {
        crate::log::line(&format!("preview audio master failed: {e}"));
        return Ok(None);
    }
    if std::fs::rename(temp.path(), &path).is_err() {
        return Ok(None);
    }
    Ok(Some(path))
}

/// Bump whenever the audio-post filter graph or any key input changes: the
/// version is hashed, so old masters get orphaned instead of played stale.
///
/// A graph rewrite still needs this human bump: the test pins this constant
/// into the key, but it cannot see that the graph changed under it. A stale
/// master is only detectable as "not this version's".
pub(super) const AUDIO_PREVIEW_VERSION: u64 = 5;

#[derive(Hash)]
struct AudioKeySide {
    path: Option<PathBuf>,
    src_in: (i64, i64),
    src_out: (i64, i64),
}

#[derive(Hash)]
enum AudioKeySeg {
    Clip {
        path: PathBuf,
        start: (i64, i64),
        end: (i64, i64),
        speed: (i64, i64),
    },
    Gap((i64, i64)),
    Transition {
        kind: u8,
        color: (u8, u8, u8),
        dur: (i64, i64),
        a: AudioKeySide,
        b: AudioKeySide,
    },
}

fn pair(t: &Seconds) -> (i64, i64) {
    (*t.numer(), *t.denom())
}

fn audio_key_side(project: &Project, side: &TransitionSource) -> AudioKeySide {
    match side {
        TransitionSource::Clip {
            asset,
            src_in,
            src_out,
            ..
        } => AudioKeySide {
            path: project.asset(*asset).map(|a| a.path.clone()),
            src_in: pair(src_in),
            src_out: pair(src_out),
        },
        TransitionSource::Black => AudioKeySide {
            path: None,
            src_in: (0, 1),
            src_out: (0, 1),
        },
    }
}

#[cfg(test)]
pub(super) fn audio_hash(project: &Project) -> u64 {
    audio_hash_for(project, AUDIO_PREVIEW_VERSION)
}

/// The version is a parameter only so a test can prove that bumping it moves
/// the key; production always passes `AUDIO_PREVIEW_VERSION`.
#[cfg(test)]
pub(super) fn audio_hash_for(project: &Project, version: u64) -> u64 {
    let flat = crate::proxy::flatten_active(project).ok();
    let view = flat.as_deref().unwrap_or(project);
    audio_hash_view(project, view, version)
}

/// Hash the audio-master input from `view` (the flattened active timeline)
/// plus the original project's recursive nested dependency digest. Flat
/// projects pass the borrowed project so their key stays byte-identical.
fn audio_hash_view(project: &Project, view: &Project, version: u64) -> u64 {
    let mut h = DefaultHasher::new();
    version.hash(&mut h);
    view.fps.map(|f| pair(&f)).hash(&mut h);
    view.audio.normalize.hash(&mut h);
    pair(&view.audio.fade_in).hash(&mut h);
    pair(&view.audio.fade_out).hash(&mut h);
    view.audio_source.hash(&mut h);
    for track in &view.timeline.tracks {
        format!("{:?}", track.kind).hash(&mut h);
        track.muted.hash(&mut h);
        let mut segs: Vec<AudioKeySeg> = Vec::new();
        for seg in &track.segments {
            match seg {
                TimelineSegment::Clip(c) => {
                    let path = view
                        .asset(c.asset)
                        .map(|a| a.path.clone())
                        .unwrap_or_default();
                    let start = pair(&c.asset_in);
                    let end = pair(&c.asset_out);
                    let speed = pair(&c.speed);
                    // A split of an unchanged-speed clip is just two adjacent
                    // source spans; the mixed audio is identical. Leave
                    // retimes unmerged because an atempo chain may not be
                    // byte-identical across an artificial seam.
                    if c.speed == Seconds::from_integer(1)
                        && let Some(AudioKeySeg::Clip {
                            path: last_path,
                            end: last_end,
                            speed: last_speed,
                            ..
                        }) = segs.last_mut()
                        && *last_path == path
                        && *last_end == start
                        && *last_speed == speed
                    {
                        *last_end = end;
                        continue;
                    }
                    segs.push(AudioKeySeg::Clip {
                        path,
                        start,
                        end,
                        speed,
                    });
                }
                TimelineSegment::Gap(g) => {
                    if let Some(AudioKeySeg::Gap((n, d))) = segs.last_mut() {
                        let total = Seconds::new(*n, *d) + g.duration;
                        *n = *total.numer();
                        *d = *total.denom();
                    } else {
                        segs.push(AudioKeySeg::Gap(pair(&g.duration)));
                    }
                }
                TimelineSegment::Text(t) => {
                    // Text is silent, like a gap on the audio key.
                    if let Some(AudioKeySeg::Gap((n, d))) = segs.last_mut() {
                        let total = Seconds::new(*n, *d) + t.duration;
                        *n = *total.numer();
                        *d = *total.denom();
                    } else {
                        segs.push(AudioKeySeg::Gap(pair(&t.duration)));
                    }
                }
                TimelineSegment::Adjustment(a) => {
                    // An adjustment layer is video-only/silent.
                    if let Some(AudioKeySeg::Gap((n, d))) = segs.last_mut() {
                        let total = Seconds::new(*n, *d) + a.duration;
                        *n = *total.numer();
                        *d = *total.denom();
                    } else {
                        segs.push(AudioKeySeg::Gap(pair(&a.duration)));
                    }
                }
                TimelineSegment::Sequence(nested) => {
                    // Only reachable if flattening failed; keep the key
                    // advancing by the unresolved span without panicking.
                    let dur = nested.duration();
                    if let Some(AudioKeySeg::Gap((n, d))) = segs.last_mut() {
                        let total = Seconds::new(*n, *d) + dur;
                        *n = *total.numer();
                        *d = *total.denom();
                    } else {
                        segs.push(AudioKeySeg::Gap(pair(&dur)));
                    }
                }
                TimelineSegment::Transition(t) => {
                    segs.push(AudioKeySeg::Transition {
                        kind: match t.kind {
                            nle_core::TransitionKind::Dissolve => 0,
                            nle_core::TransitionKind::FadeBlack => 1,
                            nle_core::TransitionKind::Dip { .. } => 2,
                        },
                        color: match t.kind {
                            nle_core::TransitionKind::Dip { color } => (color.r, color.g, color.b),
                            nle_core::TransitionKind::Dissolve
                            | nle_core::TransitionKind::FadeBlack => (0, 0, 0),
                        },
                        dur: pair(&t.dur),
                        a: audio_key_side(view, &t.a),
                        b: audio_key_side(view, &t.b),
                    });
                }
            }
        }
        segs.hash(&mut h);
    }
    for asset in &view.media {
        asset.path.hash(&mut h);
        // The master graph reads probe flags (`has_audio`); a hand-edited
        // pool entry must not keep a stale master.
        if let Ok(probe) = serde_json::to_string(&asset.probe) {
            probe.hash(&mut h);
        }
        if let Ok(meta) = std::fs::metadata(&asset.path) {
            meta.len().hash(&mut h);
            if let Ok(modified) = meta.modified()
                && let Ok(since) = modified.duration_since(UNIX_EPOCH)
            {
                since.as_secs().hash(&mut h);
                since.subsec_nanos().hash(&mut h);
            }
        }
    }
    crate::proxy::hash_nested_dependencies(project, &mut h);
    h.finish()
}

/// Render preview segments to an `edl://` URL, generating the cached black
/// filler file when a gap is present.
pub(super) fn edl_from_segments(
    project: &Project,
    project_path: &Path,
    segs: &[Segment],
) -> Result<String, PreviewError> {
    let has_gap = segs.iter().any(|s| matches!(s, Segment::Gap { .. }));
    let black = if has_gap {
        let size = project.video.as_ref().ok_or(PreviewError::NoSize)?;
        let fps = project.fps.ok_or(PreviewError::NoFps)?;
        Some(ensure_black_file(
            size.width,
            size.height,
            &fps,
            project_path,
        )?)
    } else {
        None
    };
    Ok(format!("edl://{}", assemble_edl(segs, black.as_deref())?))
}
