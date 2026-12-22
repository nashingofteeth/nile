use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use nle_core::Project;
#[cfg(any(test, feature = "tui"))]
use nle_core::Seconds;
use nle_core::timeline::{Effect, Segment, Track};

use super::RENDER_VERSION;

/// Everything the render depends on: the segment (effects, transition,
/// source spans, speed), the output geometry and frame rate, the sequence's
/// cleared audio post (callers pass `without_post`), and the media it reads
/// (path + mtime, so replacing a file invalidates).
pub(super) fn proxy_hash(project: &Project, seg: &Segment, w: u32, h: u32) -> u64 {
    proxy_hash_for(project, seg, w, h, RENDER_VERSION)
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
    let mut assets: Vec<u32> = Vec::new();
    match seg {
        Segment::Clip(c) => assets.push(c.asset),
        Segment::Transition(t) => {
            if let Some(a) = t.a.asset() {
                assets.push(a);
            }
            if let Some(b) = t.b.asset() {
                assets.push(b);
            }
        }
        Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) => {}
    }
    for id in assets {
        id.hash(&mut hasher);
        if let Some(a) = project.asset(id) {
            a.path.hash(&mut hasher);
            if let Ok(m) = std::fs::metadata(&a.path)
                && let Ok(t) = m.modified()
            {
                t.hash(&mut hasher);
            }
            // The graph reads probe flags (audio present, still, size); a
            // hand-edited pool entry must not reuse the old render.
            if let Ok(probe) = serde_json::to_string(&a.probe) {
                probe.hash(&mut hasher);
            }
        }
    }
    hasher.finish()
}

/// Hash the LUT files a segment's effects read (path + mtime). The segment JSON
/// carries only the LUT's *path*, so editing a `.cube` in place would otherwise
/// serve the old grade from the cache while export bakes the new one.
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
        Segment::Gap(_) | Segment::Text(_) => return,
    }
    for e in effects {
        if let Effect::Lut { path, .. } = e {
            path.hash(hasher);
            if let Ok(m) = std::fs::metadata(path)
                && let Ok(t) = m.modified()
            {
                t.hash(hasher);
            }
        }
    }
}

/// Hash an explicit text font's path and mtime: the segment JSON carries only
/// the path, so editing a custom font in place would otherwise serve a stale
/// proxy/still while the export bakes the new glyphs.
fn hash_text_font(seg: &Segment, hasher: &mut DefaultHasher) {
    if let Segment::Text(t) = seg
        && let Some(font) = &t.style.font
    {
        font.hash(hasher);
        if let Ok(m) = std::fs::metadata(font)
            && let Ok(t) = m.modified()
        {
            t.hash(hasher);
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
            let mut assets: Vec<u32> = Vec::new();
            match seg {
                Segment::Clip(c) => assets.push(c.asset),
                Segment::Transition(t) => {
                    assets.extend(t.a.asset());
                    assets.extend(t.b.asset());
                }
                Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) => {}
            }
            for id in assets {
                id.hash(&mut hasher);
                if let Some(a) = project.asset(id) {
                    a.path.hash(&mut hasher);
                    if let Ok(m) = std::fs::metadata(&a.path)
                        && let Ok(t) = m.modified()
                    {
                        t.hash(&mut hasher);
                    }
                    if let Ok(probe) = serde_json::to_string(&a.probe) {
                        probe.hash(&mut hasher);
                    }
                }
            }
        }
    }
    hasher.finish()
}

/// The still cache key: the same sliced composite the window proxy renders,
/// so a content or renderer change invalidates it too.
#[cfg(any(test, feature = "tui"))]
pub(crate) fn still_hash(project: &Project, at: Seconds, frame: Seconds, w: u32, h: u32) -> u64 {
    let project = super::without_post(project);
    let tracks = super::slice_tracks(&project, at, at + frame);
    span_hash(&project, &tracks, w, h)
}
