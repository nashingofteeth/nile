use super::cache::is_entry_name;
use super::graph::slice_tracks;
use super::key::{proxy_hash, proxy_hash_for, span_hash, span_hash_for, still_hash};
use super::render::proxy_canvas;
use super::*;
use nle_core::timeline::{
    Clip, CropKey, Ease, Effect, Gap, TrackKind, Transition, TransitionKind, TransitionSource,
};
use std::time::{Duration, SystemTime};

mod adjustment;
mod dip;
mod hash;
mod nested;
mod probe;
mod slice;

fn clip() -> Segment {
    Segment::Clip(Clip::new(
        1,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))
}

/// A long sequence caps its proxy's long edge at 1280 px — both axes by the
/// same factor, rounded to an even pixel (H.264/yuv420p) and never upscaled.
#[test]
fn proxy_canvas_caps_the_long_edge_and_keeps_the_aspect() {
    for (canvas, want) in [
        ((1920, 1080), (1280, 720)),
        ((3840, 2160), (1280, 720)),
        ((1440, 1080), (1280, 960)),
        ((1080, 1920), (720, 1280)),
        ((640, 360), (640, 360)),
        ((1921, 1081), (1280, 720)),
        // A scaled short edge rounds to the *nearest* even pixel: 720·1280/1281
        // is 719.44, so the proxy keeps 720 rather than flooring to 718.
        ((1281, 720), (1280, 720)),
        ((1281, 1080), (1280, 1080)),
        // Within the cap: odd axes floor to even, and a 1-px axis becomes 2.
        ((1, 1), (2, 2)),
        ((1279, 719), (1278, 718)),
    ] {
        assert_eq!(proxy_canvas(canvas, 31.0), want, "{canvas:?}");
    }
    // Tiny or odd canvases still produce a legal H.264 size and never grow
    // past the cap.
    for canvas in [(3, 5), (641, 361), (1280, 720)] {
        let (w, h) = proxy_canvas(canvas, 31.0);
        assert!(w % 2 == 0 && h % 2 == 0, "{canvas:?} -> {w}x{h} is even");
        assert!(w >= 2 && h >= 2, "{canvas:?} -> {w}x{h} is at least 2");
        assert!(
            w <= 1280 && h <= 1280,
            "{canvas:?} -> {w}x{h} stays under the cap"
        );
    }
}

fn probe_size(w: u32, h: u32) -> nle_core::RawProbe {
    nle_core::testing::Probe::new().size(w, h).build()
}

#[test]
fn needs_proxy_only_for_what_edl_cant_express() {
    let p = Project::new();
    // A plain clip and a gap play straight from source.
    assert!(!needs_proxy(&p, &clip()));
    assert!(!needs_proxy(
        &p,
        &Segment::Gap(Gap {
            duration: Seconds::from_integer(1)
        })
    ));
    // An effect clip and a transition need rendering.
    let mut c = clip();
    if let Segment::Clip(cl) = &mut c {
        cl.effects = vec![Effect::scale(2.0, 2.0)];
    }
    assert!(needs_proxy(&p, &c), "effects are rendered");
    // …and so does a retimed clip: an EDL entry plays its source at 1×.
    let mut s = clip();
    if let Segment::Clip(cl) = &mut s {
        cl.speed = Seconds::new(1, 2);
    }
    assert!(needs_proxy(&p, &s), "speed is rendered");
    // A non-stretch fit changes the framing, so `edl://` cannot express it.
    let mut fitted = Project::new();
    fitted.fit = nle_core::Fit::Contain;
    assert!(needs_proxy(&fitted, &clip()), "fit is rendered");
    assert!(needs_proxy(
        &p,
        &Segment::Transition(Transition {
            id: 1,
            dur: Seconds::from_integer(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Black,
            b: TransitionSource::Black,
        })
    ));
}

/// A clip whose picture size differs from the sequence's is scaled by the
/// export but re-framed (bars) by mpv through `edl://`, so it needs a
/// proxy too — otherwise the framing jumps at the transition beside it.
#[test]
fn a_clip_off_the_sequence_geometry_needs_a_proxy() {
    let mut p = Project::new();
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (wide, _) = p
        .add_asset("/media/wide.mp4".into(), probe_size(640, 360))
        .expect("asset");
    let (same, _) = p
        .add_asset("/media/same.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let clip_of = |asset| {
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        ))
    };
    assert!(needs_proxy(&p, &clip_of(wide)), "off the sequence size");
    assert!(
        !needs_proxy(&p, &clip_of(same)),
        "the sequence size plays raw"
    );
}

/// A span boundary from one track can fall inside another track's clip, so
/// the slice trims the edges — and a sped-up clip's source span follows its
/// rate, not the timeline delta. Muted tracks drop out (the export drops
/// them too).
#[test]
fn slice_tracks_trims_edges_and_pads() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    // v1: a 2× clip reading source 0..8 → timeline [0,4).
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: secs(0),
        asset_out: secs(8),
        speed: Seconds::from_integer(2),
        effects: Vec::new(),
        link: None,
    })];
    // v2: a clip at [1,3), and nothing after it.
    let vi = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[vi].segments = vec![
        Segment::Gap(Gap { duration: secs(1) }),
        Segment::Clip(Clip::new(2, a, secs(0), secs(2))),
        Segment::Gap(Gap { duration: secs(1) }),
    ];

    let slice = slice_tracks(&p, secs(1), secs(3)).unwrap();
    assert_eq!(slice.len(), 2);
    // v1: trimmed to [1,3) → source 2..6 (2 s).
    match &slice[0].segments[..] {
        [Segment::Clip(c)] => {
            assert_eq!((c.asset_in, c.asset_out), (secs(2), secs(6)));
            assert_eq!(c.duration(), secs(2));
        }
        other => panic!("expected one trimmed clip, got {other:?}"),
    }
    // v2: the leading gap is dropped, the clip is whole.
    match &slice[1].segments[..] {
        [Segment::Clip(c)] => assert_eq!((c.asset_in, c.asset_out), (secs(0), secs(2))),
        other => panic!("expected the whole clip, got {other:?}"),
    }
    for track in &slice {
        assert_eq!(track.end(), secs(2), "every slice spans the span");
    }

    // A track that has nothing in the span becomes one gap of the span.
    let short = slice_tracks(&p, secs(3), secs(4)).unwrap();
    match &short[1].segments[..] {
        [Segment::Gap(g)] => assert_eq!(g.duration, secs(1)),
        other => panic!("expected a gap, got {other:?}"),
    }

    // Muted tracks are not part of the export (or the composite).
    p.timeline.tracks[1].muted = true;
    assert_eq!(slice_tracks(&p, secs(1), secs(3)).unwrap().len(), 1);
}

/// A span boundary can cut a keyed-crop clip from one track. The slice's
/// head is the window that was playing at the cut, so its keys must be
/// re-based onto that head (the same rule trim/split follow) — otherwise
/// the proxy plays the animation from the old start.
#[test]
fn slice_tracks_rebases_crop_keys() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let key = |at: Seconds, x: f64| CropKey::of(at, x, 0.0, 50.0, 50.0, Ease::Linear);
    let mut c = Clip::new(1, a, secs(0), secs(3));
    c.effects = vec![Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![key(secs(0), 10.0), key(secs(2), 30.0)],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.tracks[0].segments = vec![Segment::Clip(c)];

    let slice = slice_tracks(&p, secs(1), secs(3)).unwrap();
    let Some(Segment::Clip(clipped)) = slice[0]
        .segments
        .iter()
        .find(|s| matches!(s, Segment::Clip(_)))
    else {
        panic!("the clip is in the slice: {:?}", slice[0].segments);
    };
    let Effect::Crop { keys, origin, .. } = &clipped.effects[0] else {
        panic!("the slice keeps the keyed crop");
    };
    assert_eq!(*origin, secs(1), "the slice advances the origin");
    assert_eq!(keys[0].at, secs(0), "the authored keys are untouched");
    assert_eq!(keys[1].at, secs(2));
    assert_eq!(
        clipped.effects[0]
            .crop_window_at(secs(0), clipped.duration())
            .expect("the slice samples its head")
            .x,
        20.0,
        "the window at the trim offset is still on the authored line"
    );

    // A slice cuts the tail without rewriting the keys: the authored 0→3
    // line is still sampled at local 0 and at the [1, 2) slice end.
    let mut long = Clip::new(2, a, secs(0), secs(10));
    long.effects = vec![Effect::Crop {
        x: 10.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![key(secs(0), 10.0), key(secs(3), 40.0)],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.tracks[0].segments = vec![Segment::Clip(long)];
    let slice = slice_tracks(&p, secs(1), secs(2)).unwrap();
    let Some(Segment::Clip(clipped)) = slice[0]
        .segments
        .iter()
        .find(|s| matches!(s, Segment::Clip(_)))
    else {
        panic!("the clip is in the slice: {:?}", slice[0].segments);
    };
    let Effect::Crop { keys, origin, .. } = &clipped.effects[0] else {
        panic!("the slice keeps the keyed crop");
    };
    assert_eq!(*origin, secs(1), "both ends cut by moving the origin");
    assert_eq!(keys.len(), 2, "the authored keys are untouched");
    assert_eq!(
        clipped.effects[0]
            .crop_window_at(secs(0), clipped.duration())
            .expect("the slice samples its head")
            .x,
        20.0,
        "the head samples the original pass"
    );
    assert_eq!(
        nle_core::timeline::crop_passes(&clipped.effects[0], clipped.duration())
            .last()
            .expect("the slice has a pass")
            .window_at(clipped.duration())
            .x,
        30.0,
        "the slice end stays on the authored 0→3 line"
    );

    // Past-end key: a 10 s clip with keys 0 and 18 keeps the authored
    // 0→18 ramp and only renders to 10 s, so at 9.5 s x is 190/9. Adjacent
    // slices [9, 9.5) and [9.5, 10) must meet at that same render, not
    // compress from the sliced length.
    let effect = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 50.0,
        h: 50.0,
        keys: vec![key(secs(0), 0.0), key(secs(18), 40.0)],
        origin: Seconds::from_integer(0),
    };
    let mut stretched = Clip::new(3, a, secs(0), secs(10));
    stretched.effects = vec![effect.clone()];
    p.timeline.tracks[0].segments = vec![Segment::Clip(stretched)];
    let original = nle_core::timeline::crop_passes(&effect, secs(10))
        .last()
        .expect("the clip has a pass")
        .window_at(Seconds::new(19, 2))
        .x;
    assert!((original - 190.0 / 9.0).abs() < 1e-9, "{original}");

    let first = slice_tracks(&p, secs(9), Seconds::new(19, 2)).unwrap();
    let Some(Segment::Clip(head)) = first[0]
        .segments
        .iter()
        .find(|s| matches!(s, Segment::Clip(_)))
    else {
        panic!("the clip is in the first slice: {:?}", first[0].segments);
    };
    let first_end = nle_core::timeline::crop_passes(&head.effects[0], head.duration())
        .last()
        .expect("the slice has a pass")
        .window_at(head.duration())
        .x;
    assert!(
        (first_end - original).abs() < 1e-9,
        "the first slice ends on the render: {first_end} vs {original}"
    );

    let second = slice_tracks(&p, Seconds::new(19, 2), secs(10)).unwrap();
    let Some(Segment::Clip(tail)) = second[0]
        .segments
        .iter()
        .find(|s| matches!(s, Segment::Clip(_)))
    else {
        panic!("the clip is in the second slice: {:?}", second[0].segments);
    };
    let second_head = nle_core::timeline::crop_passes(&tail.effects[0], tail.duration())
        .first()
        .expect("the slice has a pass")
        .window_at(Seconds::from_integer(0))
        .x;
    assert!(
        (second_head - original).abs() < 1e-9,
        "the next slice starts on the render: {second_head} vs {original}"
    );
}

/// A static crop in a sliced span must stay static. Re-basing used to push
/// the base window as a key at 0, silently turning the crop keyed — and a
/// keyed crop refuses a second effect (here `eq`), so the composite graph
/// stopped compiling.
#[test]
fn slice_tracks_keeps_a_static_crop_static() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let mut c = Clip::new(1, a, secs(0), secs(3));
    c.effects = vec![
        Effect::Crop {
            x: 10.0,
            y: 0.0,
            w: 50.0,
            h: 50.0,
            keys: Vec::new(),
            origin: Seconds::from_integer(0),
        },
        Effect::eq(0.1, 1.0, 1.0),
    ];
    p.timeline.tracks[0].segments = vec![Segment::Clip(c)];

    let slice = slice_tracks(&p, secs(1), secs(3)).unwrap();
    let Some(Segment::Clip(clipped)) = slice[0]
        .segments
        .iter()
        .find(|s| matches!(s, Segment::Clip(_)))
    else {
        panic!("the clip is in the slice: {:?}", slice[0].segments);
    };
    let Effect::Crop { keys, .. } = &clipped.effects[0] else {
        panic!("the slice keeps the crop");
    };
    assert!(keys.is_empty(), "a static crop stays static: {keys:?}");
    assert!(!clipped.effects.iter().any(Effect::is_keyed_crop));

    // It compiles alone (single-track proxy)…
    p.timeline.tracks = slice;
    nle_ffmpeg::compile_export(&p).expect("static crop + eq compiles");
    // …and as a composite span beside an audible track, which takes the
    // multi-track export path (the other keyed-crop guard).
    p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks = slice_tracks(&p, secs(1), secs(3)).unwrap();
    nle_ffmpeg::compile_export(&p).expect("the composite span compiles");
}

/// A span is widened to contain a transition whole, so the slice must keep
/// it as-is — not try to cut a crossfade (the monitor used to panic here).
#[test]
fn slice_tracks_keeps_a_transition_whole() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    // [clip 0..1][transition 1..2][clip 2..3]
    p.timeline.tracks[0].segments = vec![
        Segment::Clip(Clip::new(1, a, secs(0), secs(1))),
        Segment::Transition(Transition {
            id: 3,
            dur: secs(1),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: a,
                src_in: secs(0),
                src_out: secs(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: secs(0),
                src_out: secs(1),
                effects: Vec::new(),
                owner: None,
            },
        }),
        Segment::Clip(Clip::new(2, a, secs(0), secs(1))),
    ];
    let slice = slice_tracks(&p, secs(0), secs(3)).unwrap();
    assert!(
        slice[0]
            .segments
            .iter()
            .any(|s| matches!(s, Segment::Transition(_))),
        "the blend is kept whole: {:?}",
        slice[0].segments
    );
}

/// Editing a LUT file in place must re-render: the segment JSON carries
/// only its path, so the file's mtime is the signal that the grade changed.
#[test]
fn proxy_hash_tracks_lut_files() {
    let dir = tempfile::tempdir().unwrap();
    let lut = dir.path().join("g.cube");
    std::fs::write(&lut, "LUT_3D_SIZE 2\n").unwrap();
    let mut c = clip();
    if let Segment::Clip(cl) = &mut c {
        cl.effects = vec![Effect::lut(lut.display().to_string())];
    }
    let p = Project::new();
    let before = proxy_hash(&p, &c, 320, 240);
    // Rewrite the file with a later mtime.
    let f = std::fs::File::options().write(true).open(&lut).unwrap();
    f.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(5))
        .unwrap();
    assert_ne!(
        proxy_hash(&p, &c, 320, 240),
        before,
        "a changed LUT file invalidates the proxy"
    );
}

#[test]
fn proxy_hash_tracks_the_segment() {
    let p = Project::new();
    let a = clip();
    let mut b = clip();
    if let Segment::Clip(cl) = &mut b {
        cl.effects = vec![Effect::scale(2.0, 2.0)];
    }
    let ha = proxy_hash(&p, &a, 320, 240);
    assert_eq!(ha, proxy_hash(&p, &a, 320, 240), "stable");
    assert_ne!(ha, proxy_hash(&p, &b, 320, 240), "effects change it");
    let mut s = clip();
    if let Segment::Clip(cl) = &mut s {
        cl.speed = Seconds::new(1, 2);
    }
    assert_ne!(ha, proxy_hash(&p, &s, 320, 240), "speed changes it");
    assert_ne!(
        ha,
        proxy_hash(&p, &a, 640, 480),
        "geometry is part of the key"
    );
    // The render bakes the frame rate in, so it must be too.
    let mut p24 = Project::new();
    p24.fps = Some(Seconds::from_integer(24));
    let mut p30 = Project::new();
    p30.fps = Some(Seconds::from_integer(30));
    assert_ne!(
        proxy_hash(&p24, &a, 320, 240),
        proxy_hash(&p30, &a, 320, 240),
        "frame rate is part of the key"
    );
    let mut pfit = Project::new();
    pfit.fit = nle_core::Fit::Cover;
    assert_ne!(
        ha,
        proxy_hash(&pfit, &a, 320, 240),
        "fit is part of the key"
    );
}

/// The proxy clears the sequence's audio post before hashing: the post is
/// baked by the one continuous master, so changing it must not invalidate a
/// picture/plain-audio proxy.
#[test]
fn proxy_hash_ignores_the_sequence_audio_post() {
    let seg = clip();
    let plain = proxy_hash(&without_post(&Project::new()), &seg, 320, 240);
    let audio = |normalize: bool, fade_in: Seconds, fade_out: Seconds| {
        let mut p = Project::new();
        p.audio = nle_core::AudioSettings {
            normalize,
            fade_in,
            fade_out,
        };
        proxy_hash(&without_post(&p), &seg, 320, 240)
    };
    assert_eq!(
        audio(true, Seconds::from_integer(0), Seconds::from_integer(0)),
        plain,
        "normalize is cleared before hashing"
    );
    assert_eq!(
        audio(false, Seconds::new(1, 2), Seconds::from_integer(0)),
        plain,
        "fade-in is cleared before hashing"
    );
    assert_eq!(
        audio(false, Seconds::from_integer(0), Seconds::new(1, 4)),
        plain,
        "fade-out is cleared before hashing"
    );
}

/// A composite span is hashed after the same post clear as a segment.
#[test]
fn span_hash_ignores_the_sequence_audio_post() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(1, a, secs(0), secs(2)))];
    let tracks = slice_tracks(&p, secs(0), secs(2)).unwrap();
    let span = |p: &Project| span_hash(&without_post(p), &tracks, 320, 240);
    let plain = span(&p);

    let mut normalize = p.clone();
    normalize.audio.normalize = true;
    assert_eq!(
        span(&normalize),
        plain,
        "normalize is cleared before hashing"
    );

    let mut fade_in = p.clone();
    fade_in.audio.fade_in = Seconds::new(1, 2);
    assert_eq!(span(&fade_in), plain, "fade-in is cleared before hashing");

    let mut fade_out = p.clone();
    fade_out.audio.fade_out = Seconds::new(1, 4);
    assert_eq!(span(&fade_out), plain, "fade-out is cleared before hashing");

    let mut fit = p.clone();
    fit.fit = nle_core::Fit::Contain;
    assert_ne!(span(&fit), plain, "fit is part of the key");

    let mut tracks_only = p.clone();
    tracks_only.audio_source = nle_core::AudioSource::Tracks;
    assert_ne!(
        span(&tracks_only),
        plain,
        "the sound source is part of the span key"
    );
}

/// A still is hashed without the post too: `still_quiet` nullsinks the audio
/// and strips normalize/fades, so a post change cannot alter the PNG.
#[test]
fn still_hash_ignores_the_sequence_audio_post() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    p.timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(1, a, secs(0), secs(2)))];
    let plain = still_hash(&p, secs(0), secs(1), 320, 240).unwrap();
    let mut post = p.clone();
    post.audio.normalize = true;
    post.audio.fade_in = Seconds::new(1, 2);
    assert_eq!(
        still_hash(&post, secs(0), secs(1), 320, 240).unwrap(),
        plain,
        "a still ignores the sequence audio post"
    );
}

/// Write a cache entry of `len` bytes and stamp it `age` before `now`.
fn entry(dir: &Path, name: &str, len: usize, age: Duration, now: SystemTime) {
    let path = dir.join(name);
    std::fs::write(&path, vec![0u8; len]).unwrap();
    let file = std::fs::File::options().write(true).open(&path).unwrap();
    file.set_times(std::fs::FileTimes::new().set_modified(now - age))
        .unwrap();
}

#[test]
fn prune_removes_old_entries_and_only_entries() {
    let dir = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let old = Duration::from_secs(31 * 24 * 3600);
    let young = Duration::from_secs(24 * 3600);
    entry(dir.path(), "abcd.mp4", 10, old, now);
    entry(dir.path(), "beef.tmp-77.mp4", 5, old, now); // crashed render
    entry(dir.path(), "dead.mkv", 7, old, now); // export chunk
    entry(dir.path(), "f00d.png", 4, old, now); // preview still
    entry(dir.path(), "cafe.mp4", 20, young, now);
    entry(dir.path(), "notes.txt", 3, old, now); // not ours
    std::fs::create_dir(dir.path().join("sub")).unwrap();

    let r = prune_at(dir.path(), Duration::from_secs(30 * 24 * 3600), now, false).unwrap();
    assert_eq!(r.removed, 4, "{r:?}");
    assert_eq!(r.bytes, 26);
    assert_eq!(r.kept, 1);
    assert_eq!(r.kept_bytes, 20);
    assert_eq!(r.failed, 0);
    assert!(!dir.path().join("abcd.mp4").exists());
    assert!(!dir.path().join("beef.tmp-77.mp4").exists());
    assert!(!dir.path().join("dead.mkv").exists());
    assert!(!dir.path().join("f00d.png").exists());
    assert!(dir.path().join("cafe.mp4").exists());
    assert!(dir.path().join("notes.txt").exists());
    assert!(dir.path().join("sub").is_dir());
    assert!(
        r.summary(false)
            .starts_with("removed 4 proxy renders (0 KB)")
    );
}

#[test]
fn a_dry_run_reports_without_removing() {
    let dir = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    let old = Duration::from_secs(31 * 24 * 3600);
    entry(dir.path(), "abcd.mp4", 10, old, now);

    let r = prune_at(dir.path(), Duration::from_secs(30 * 24 * 3600), now, true).unwrap();
    assert_eq!((r.removed, r.bytes, r.kept), (1, 10, 0));
    assert!(dir.path().join("abcd.mp4").exists(), "dry run keeps it");
    assert!(r.summary(true).starts_with("would remove 1 proxy render"));
}

#[test]
fn pruning_a_missing_directory_is_an_empty_pass() {
    let dir = tempfile::tempdir().unwrap().path().join("nope");
    let r = prune_at(&dir, Duration::ZERO, SystemTime::now(), false).unwrap();
    assert_eq!(r, PruneReport::default());
}

#[test]
fn a_future_mtime_counts_as_new() {
    let dir = tempfile::tempdir().unwrap();
    let now = SystemTime::now();
    entry(
        dir.path(),
        "abcd.mp4",
        4,
        Duration::ZERO,
        now + Duration::from_secs(60),
    );
    let r = prune_at(dir.path(), Duration::ZERO, now, false).unwrap();
    assert_eq!((r.removed, r.kept), (0, 1), "clock skew keeps the entry");
}

#[test]
fn proxies_live_in_the_project_state() {
    let dir = proxy_cache_dir(Path::new("video/nile.json"));
    assert_eq!(dir.file_name(), Some(std::ffi::OsStr::new("proxy")));
    assert_eq!(
        dir.parent().and_then(Path::file_name),
        Some(std::ffi::OsStr::new("cache"))
    );
    let state = dir.parent().unwrap().parent().unwrap();
    assert_eq!(state, Path::new("video/.nile/project-nile.json"));
}

#[test]
fn entry_names_are_narrow() {
    for ok in [
        "a.mp4",
        "0123456789abcdef.mp4",
        "dead.tmp-1.mp4",
        "dead.mkv",
        "dead.m4a",
        "dead.wave",
        "dead.wav",
        "dead.json",
        "dead.jsonl",
        "dead.rgb",
        "dead.raw",
        "dead.png",
        "dead.tmp-1.png",
        "dead.tmp-1.mkv",
        "dead.tmp-A1b2.mkv",
        "dead.tmp-1.json",
        "dead.tmp-1.rgb",
        "dead.tmp-123-4.raw",
        "dead.tmp-123-4.json",
    ] {
        assert!(is_entry_name(ok), "{ok}");
    }
    for no in [
        "notes.txt",
        ".mp4",
        "0123456789abcdef0.mp4", // 17 hex digits: not a u64 hash
        "xyz.mp4",               // not hex
        "dead.tmp-.mp4",
        "dead.mp4.bak",
        "dead.mkv.bak",
        "notes.json", // not a cache hash
        "notes.rgb",
        "notes.raw",
        "notes.png",
        "dead.tmp-.raw",
    ] {
        assert!(!is_entry_name(no), "{no}");
    }
}

#[test]
fn a_tracks_only_video_clip_with_audio_needs_a_proxy() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "cam.mp4".into(),
            nle_core::testing::Probe::new().audio().build(),
        )
        .expect("asset");
    let video = Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ));
    p.timeline.video_track_mut().unwrap().segments = vec![video.clone()];
    assert!(!needs_proxy(&p, &video), "mix plays the source as-is");

    p.audio_source = nle_core::AudioSource::Tracks;
    assert!(
        needs_proxy(&p, &video),
        "edl would play the embedded camera audio the export silences"
    );

    let audio = p.timeline.add_track(TrackKind::Audio);
    let mic = Segment::Clip(Clip::new(
        2,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ));
    p.timeline.tracks[audio].segments = vec![mic.clone()];
    assert!(
        !needs_proxy(&p, &mic),
        "an audio track still plays directly"
    );
}

/// Every preview proxy caps its long edge; a monitor-sized picture does not
/// need 4K pixels even for a short clip.
#[test]
fn every_proxy_caps_the_long_edge() {
    for (canvas, want) in [
        ((1920, 1080), (1280, 720)),
        ((3840, 2160), (1280, 720)),
        ((1080, 1920), (720, 1280)),
        ((1921, 1081), (1280, 720)),
        ((1, 1), (2, 2)),
    ] {
        assert_eq!(proxy_canvas(canvas, 10.0), want, "{canvas:?}");
    }
}

/// The render meaning is part of the cache key. Bump this with any graph
/// change, or the monitor keeps serving a stale span after an update.
#[test]
fn the_render_version_is_pinned() {
    assert_eq!(RENDER_VERSION, 17);
}

#[test]
fn an_image_clip_needs_a_proxy() {
    let mut p = Project::new();
    let mut probe = probe_size(320, 240);
    probe.format.format_name = "image2".into();
    let (asset, _) = p
        .add_asset("/media/still.jpg".into(), probe)
        .expect("asset");
    let seg = Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(5),
    ));
    assert!(
        needs_proxy(&p, &seg),
        "edl:// cannot hold a still for the clip's length"
    );
}

#[test]
fn a_proxy_ignores_the_sequence_audio_post() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    p.audio.normalize = true;
    p.audio.fade_in = Seconds::new(1, 2);
    let (asset, _) = p
        .add_asset("/media/a.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let seg = Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ));
    let cleared = without_post(&p);
    assert_eq!(cleared.audio, nle_core::AudioSettings::default());
    assert!(p.audio.normalize, "the source project is untouched");
    assert_ne!(
        proxy_hash(&p, &seg, 320, 240),
        proxy_hash(&cleared, &seg, 320, 240),
        "the proxy key follows the cleared post, so an old post-baked entry is not reused"
    );
}

#[test]
fn a_text_segment_always_needs_a_proxy_and_keeps_its_trimmed_span() {
    use nle_core::timeline::{TextSegment, TextStyle};
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    let probe = nle_core::testing::probe_video("10");
    p.add_asset("/media/red.mp4".into(), probe).expect("asset");
    let seg = Segment::Text(TextSegment {
        id: 9,
        duration: secs(3),
        text: "Hi".into(),
        style: TextStyle::default(),
    });
    assert!(needs_proxy(&p, &seg), "drawtext is not an edl:// entry");
    assert!(!needs_proxy(&p, &Segment::Gap(Gap { duration: secs(1) })));
    let sliced = trim_segment(&p, &seg, secs(1), secs(1)).unwrap();
    match sliced {
        Segment::Text(t) => {
            assert_eq!(t.id, 9);
            assert_eq!(t.text, "Hi");
            assert_eq!(t.duration, secs(1));
        }
        other => panic!("expected text, got {other:?}"),
    }
}
