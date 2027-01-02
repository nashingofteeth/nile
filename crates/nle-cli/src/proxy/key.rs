use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::PathBuf;

use nle_core::Project;
#[cfg(any(test, feature = "tui"))]
use nle_core::Seconds;
use nle_core::flatten_sequence;
use nle_core::timeline::{Effect, NestedSequence, Segment, Timeline, Track};

use super::RENDER_VERSION;

/// Everything the render depends on: the segment (effects, transition,
/// source spans, speed), the output geometry and frame rate, the sequence's
/// cleared audio post (callers pass `without_post`), and the media it reads
/// (path + mtime, so replacing a file invalidates).
pub(super) fn proxy_hash(project: &Project, seg: &Segment, w: u32, h: u32) -> u64 {
    proxy_hash_for(project, seg, w, h, RENDER_VERSION)
}

/// Hash every nested child sequence the active timeline references, including
/// each nested trim window and recursive child references. The digest is
/// appended only when a nested segment exists, so flat cache keys stay
/// byte-identical; editing any referenced child (even outside the proxied
/// segment) moves the key and invalidates parent preview/proxy caches.
pub(crate) fn hash_nested_dependencies(project: &Project, hasher: &mut DefaultHasher) {
    let Some(active) = project.sequence(project.active_id()) else {
        return;
    };
    if !has_nested(&active.timeline) {
        return;
    }
    const TAG: u64 = 0x6e65_7374_6564_5f64;
    TAG.hash(hasher);
    let mut stack = vec![active.id];
    hash_timeline_refs(project, &active.timeline, hasher, &mut stack);
}

fn has_nested(timeline: &Timeline) -> bool {
    timeline.tracks.iter().any(|track| {
        track
            .segments
            .iter()
            .any(|segment| matches!(segment, Segment::Sequence(_)))
    })
}

fn hash_timeline_refs(
    project: &Project,
    timeline: &Timeline,
    hasher: &mut DefaultHasher,
    stack: &mut Vec<u32>,
) {
    for track in &timeline.tracks {
        for segment in &track.segments {
            if let Segment::Sequence(nested) = segment {
                hash_nested_ref(project, nested, hasher, stack);
            }
        }
    }
}

fn hash_nested_ref(
    project: &Project,
    nested: &NestedSequence,
    hasher: &mut DefaultHasher,
    stack: &mut Vec<u32>,
) {
    nested.id.hash(hasher);
    nested.sequence.hash(hasher);
    nested.sequence_in.hash(hasher);
    nested.sequence_out.hash(hasher);
    let Some(child) = project.sequence(nested.sequence) else {
        0u8.hash(hasher);
        return;
    };
    if stack.contains(&child.id) {
        1u8.hash(hasher);
        return;
    }
    stack.push(child.id);
    // Rendering-relevant child state; the audio post is excluded because
    // proxies clear it (the audio master hashes the parent post separately)
    // and flattening already refuses a child/parent post mismatch.
    child.id.hash(hasher);
    child.fps.map(|f| (*f.numer(), *f.denom())).hash(hasher);
    child
        .video
        .as_ref()
        .map(|v| (v.width, v.height))
        .hash(hasher);
    child.fit.hash(hasher);
    child.audio_source.hash(hasher);
    if let Ok(json) = serde_json::to_string(&child.export_preset) {
        json.hash(hasher);
    }
    if let Ok(json) = serde_json::to_string(&child.timeline) {
        json.hash(hasher);
    }
    // Hash the child's flattened leaf media/filter/text inputs too: a bare
    // `Segment::Sequence` proxy key otherwise misses asset path/mtime/probe and
    // LUT/matte/font file mtimes inside the child.
    match flatten_sequence(
        project,
        child.id,
        Some((nested.sequence_in, nested.sequence_out)),
    ) {
        Ok(flat) => hash_flattened_media(project, &flat.timeline, hasher),
        Err(_) => hash_flattened_media(project, &child.timeline, hasher),
    }
    hash_timeline_refs(project, &child.timeline, hasher, stack);
    stack.pop();
}

/// Hash every leaf segment's assets (path + mtime + probe) and external
/// effect/text files (LUTs, mattes, fonts) for a flattened timeline view.
fn hash_flattened_media(project: &Project, timeline: &Timeline, hasher: &mut DefaultHasher) {
    for track in &timeline.tracks {
        for seg in &track.segments {
            hash_lut_files(seg, hasher);
            hash_text_font(seg, hasher);
            for id in segment_assets(seg) {
                hash_asset(project, id, hasher);
            }
        }
    }
}

fn segment_assets(seg: &Segment) -> Vec<u32> {
    match seg {
        Segment::Clip(c) => vec![c.asset],
        Segment::Transition(t) => t.a.asset().into_iter().chain(t.b.asset()).collect(),
        Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
            Vec::new()
        }
    }
}

fn hash_asset(project: &Project, id: u32, hasher: &mut DefaultHasher) {
    id.hash(hasher);
    if let Some(a) = project.asset(id) {
        a.path.hash(hasher);
        if let Ok(m) = std::fs::metadata(&a.path)
            && let Ok(t) = m.modified()
        {
            t.hash(hasher);
        }
        // The graph reads probe flags (audio present, still, size); a
        // hand-edited pool entry must not reuse the old render.
        if let Ok(probe) = serde_json::to_string(&a.probe) {
            probe.hash(hasher);
        }
    }
}

/// The version is a parameter only so tests can prove bumping it moves the key.
pub(super) fn proxy_hash_for(
    project: &Project,
    seg: &Segment,
    w: u32,
    h: u32,
    version: u64,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    version.hash(&mut hasher);
    if let Ok(s) = serde_json::to_string(seg) {
        s.hash(&mut hasher);
    }
    hash_lut_files(seg, &mut hasher);
    hash_text_font(seg, &mut hasher);
    w.hash(&mut hasher);
    h.hash(&mut hasher);
    // The render bakes the project rate in (`fps=…`), so it belongs in the
    // key too: the same segment in a 24 fps and a 30 fps project must not
    // share an entry.
    project.fps.hash(&mut hasher);
    // The proxy clears the sequence's audio post (the master owns it), so
    // this hashes the default; an audio-post change must not invalidate the
    // picture/plain-audio proxy.
    project.audio.hash(&mut hasher);
    // …and the sequence fit, which changes the clip's scale/pad/crop.
    project.fit.hash(&mut hasher);
    // …and the sound source, which decides whether a video clip's audio is
    // rendered or replaced with silence.
    project.audio_source.hash(&mut hasher);
    for id in segment_assets(seg) {
        hash_asset(project, id, &mut hasher);
    }
    hash_nested_dependencies(project, &mut hasher);
    if let Segment::Sequence(nested) = seg {
        const TAG: u64 = 0x6e65_7374_6564_5f73;
        TAG.hash(&mut hasher);
        let mut stack = vec![project.active_id()];
        hash_nested_ref(project, nested, &mut hasher, &mut stack);
    }
    hasher.finish()
}

/// Hash the external files a segment's effects read (LUT `.cube` and image-matte
/// masks: path + mtime). The segment JSON carries only the *path*, so editing a
/// file in place would otherwise serve stale pixels from the cache while export
/// reads the new one.
pub(super) fn hash_lut_files(seg: &Segment, hasher: &mut DefaultHasher) {
    let mut effects: Vec<&Effect> = Vec::new();
    match seg {
        Segment::Clip(c) => effects.extend(c.effects.iter()),
        Segment::Transition(t) => {
            // A transition renders its neighbours' material, effects included.
            for side in [&t.a, &t.b] {
                if let nle_core::timeline::TransitionSource::Clip { effects: fx, .. } = side {
                    effects.extend(fx.iter());
                }
            }
        }
        Segment::Adjustment(a) => effects.extend(a.effects.iter()),
        Segment::Gap(_) | Segment::Text(_) | Segment::Sequence(_) => return,
    }
    for e in effects {
        let paths: Vec<&str> = match e {
            Effect::Lut { path, keys, .. } => std::iter::once(path.as_str())
                .chain(keys.iter().map(|key| key.path.as_str()))
                .collect(),
            Effect::ImageMatte { path, keys, .. } => std::iter::once(path.as_str())
                .chain(keys.iter().map(|key| key.path.as_str()))
                .collect(),
            _ => continue,
        };
        for path in paths {
            path.hash(hasher);
            if let Ok(m) = std::fs::metadata(path)
                && let Ok(t) = m.modified()
            {
                t.hash(hasher);
            }
        }
    }
}

/// Hash the font file a text segment reads (path + mtime): the segment JSON
/// carries only an explicit path, and a default style resolves a system font at
/// compile time, so either font changing in place would serve a stale proxy.
fn hash_text_font(seg: &Segment, hasher: &mut DefaultHasher) {
    hash_text_font_with(seg, hasher, |style| {
        nle_ffmpeg::graph::resolved_text_font(style)
            .ok()
            .or_else(|| style.font.as_ref().map(PathBuf::from))
    });
}

pub(super) fn hash_text_font_with(
    seg: &Segment,
    hasher: &mut DefaultHasher,
    resolve: impl FnOnce(&nle_core::timeline::TextStyle) -> Option<PathBuf>,
) {
    if let Segment::Text(t) = seg
        && let Some(path) = resolve(&t.style)
    {
        path.hash(hasher);
        if let Ok(m) = std::fs::metadata(&path)
            && let Ok(mtime) = m.modified()
        {
            mtime.hash(hasher);
        }
    }
}

/// The cache key for a composite span: every sliced track (kinds, effects,
/// transitions, speeds), the output geometry and rate, the cleared audio post
/// and sound source, and each asset the slice reads (path + mtime, so
/// replacing a file invalidates).
pub(super) fn span_hash(project: &Project, tracks: &[Track], w: u32, h: u32) -> u64 {
    span_hash_for(project, tracks, w, h, RENDER_VERSION)
}

/// The version is a parameter only so tests can prove bumping it moves the key.
pub(super) fn span_hash_for(
    project: &Project,
    tracks: &[Track],
    w: u32,
    h: u32,
    version: u64,
) -> u64 {
    let mut hasher = DefaultHasher::new();
    version.hash(&mut hasher);
    for track in tracks {
        if let Ok(json) = serde_json::to_string(track) {
            json.hash(&mut hasher);
        }
    }
    w.hash(&mut hasher);
    h.hash(&mut hasher);
    project.fps.hash(&mut hasher);
    // The composite is the export graph too: fit, cleared audio post and the
    // sound source included.
    project.fit.hash(&mut hasher);
    project.audio.hash(&mut hasher);
    project.audio_source.hash(&mut hasher);
    for track in tracks {
        for seg in &track.segments {
            hash_lut_files(seg, &mut hasher);
            hash_text_font(seg, &mut hasher);
            for id in segment_assets(seg) {
                hash_asset(project, id, &mut hasher);
            }
        }
    }
    hash_nested_dependencies(project, &mut hasher);
    hasher.finish()
}

/// The still cache key: the same sliced composite the window proxy renders,
/// so a content or renderer change invalidates it too.
#[cfg(any(test, feature = "tui"))]
pub(crate) fn still_hash(
    project: &Project,
    at: Seconds,
    frame: Seconds,
    w: u32,
    h: u32,
) -> Result<u64, super::ProxyError> {
    // Slice (and flatten nested windows) before clearing the post so child
    // settings still match the parent; span_hash hashes the original view's
    // nested dependency digest.
    let tracks = super::slice_tracks(project, at, at + frame)?;
    let project = super::without_post(project);
    Ok(span_hash(&project, &tracks, w, h))
}
