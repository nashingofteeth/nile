//! Windowed proxy plan and the ready-build contract. The decide half is pure
//! (`plan`/`render_order`/`split`); the ready-build test renders real 1 s
//! windows so it proves the shape the TUI receives before ffmpeg runs for the
//! whole span.

use super::*;

use crate::preview::composite::{Window, WindowKind};
use crate::preview::windows::{UnitKind, plan, plan_focus, raw_unit, render_order};

use nle_core::RawProbe;
use nle_core::VideoSettings;
use nle_core::timeline::{
    Clip as TimelineClip, Effect, Gap as TimelineGap, Transition, TransitionKind, TransitionSource,
};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn probe_with_audio(duration: &str) -> RawProbe {
    nle_core::testing::probe_report(duration)
}

fn eq_effect() -> Effect {
    Effect::eq(0.1, 1.0, 1.0)
}

fn effect_clip(id: u32, asset: u32, asset_in: Seconds, asset_out: Seconds) -> TimelineSegment {
    TimelineSegment::Clip(TimelineClip {
        id,
        asset,
        asset_in,
        asset_out,
        speed: secs(1),
        effects: vec![eq_effect()],
        link: None,
    })
}

fn clip(id: u32, asset: u32, asset_in: Seconds, asset_out: Seconds) -> TimelineSegment {
    TimelineSegment::Clip(TimelineClip {
        id,
        asset,
        asset_in,
        asset_out,
        speed: secs(1),
        effects: Vec::new(),
        link: None,
    })
}

fn video_project() -> Project {
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let _ = p
        .add_asset("/media/red.mp4".into(), probe_report("30"))
        .expect("asset");
    p
}

/// A solid 320×240, 30 fps, video-only test clip.
fn write_media(dir: &Path, name: &str, seconds: &str) -> PathBuf {
    use std::process::Command;
    let path = dir.join(name);
    let source = format!("color=c=red:s=320x240:d={seconds}:r=30");
    let status = Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            &source,
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&path)
        .status()
        .expect("spawn ffmpeg");
    assert!(status.success(), "generate {name}");
    path
}

/// Parse `edl://%len%path,start,length;…` into `(path, start, length)`, so a
/// test asserts the actual entries the monitor is handed, not just path counts.
fn edl_entries(url: &str) -> Vec<(PathBuf, Seconds, Seconds)> {
    use nle_core::time::parse_time;
    let text = url.strip_prefix("edl://").expect("an edl:// URL");
    let mut out = Vec::new();
    let mut i = 0;
    while i < text.len() {
        assert_eq!(&text[i..i + 1], "%", "an EDL quote at {i}");
        let close = i + 1 + text[i + 1..].find('%').expect("a length prefix");
        let len: usize = text[i + 1..close].parse().expect("the length prefix");
        let path = PathBuf::from(&text[close + 1..close + 1 + len]);
        let tail = &text[close + 1 + len..];
        let end = tail.find(';').unwrap_or(tail.len());
        let fields: Vec<&str> = tail[..end].trim_start_matches(',').split(',').collect();
        assert_eq!(fields.len(), 2, "start,length after the path");
        out.push((
            path,
            parse_time(fields[0]).expect("start"),
            parse_time(fields[1]).expect("length"),
        ));
        if end == tail.len() {
            break;
        }
        i = close + 1 + len + end + 1;
    }
    out
}

// A 20 s proxy clip becomes [0,6),[6,12),[12,18),[18,20): at most the 6 s
// constant, never zero-length, and every unit sums to the timeline.
#[test]
fn a_twenty_second_proxy_clip_is_six_second_windows() {
    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![effect_clip(1, 1, secs(0), secs(20))];
    let units = plan(&p, secs(PROXY_WINDOW_SECS)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(
        ranges,
        vec![
            (secs(0), secs(6)),
            (secs(6), secs(12)),
            (secs(12), secs(18)),
            (secs(18), secs(20)),
        ]
    );
    assert!(
        units.iter().all(|u| u.needs_render()),
        "every window is a proxy render"
    );
    assert_eq!(
        units.iter().fold(secs(0), |acc, u| acc + u.length()),
        secs(20),
        "the windows sum to the timeline"
    );
}

// Text and adjustment proxies are sliced per window like clips: a 20 s title
// must not become one unbounded ffmpeg render. Text windows re-trim the
// segment length; an adjustment forces a composite span that also stays
// bounded.
#[test]
fn a_long_text_and_adjustment_proxies_are_windowed() {
    use nle_core::timeline::{AdjustmentSegment, TextSegment, TextStyle};

    let want = vec![
        (secs(0), secs(6)),
        (secs(6), secs(12)),
        (secs(12), secs(18)),
        (secs(18), secs(20)),
    ];

    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![TimelineSegment::Text(TextSegment {
        id: 1,
        duration: secs(20),
        text: "Title".into(),
        style: TextStyle::default(),
    })];
    let units = plan(&p, secs(PROXY_WINDOW_SECS)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(ranges, want, "a 20 s text splits into <=6 s windows");
    assert!(units.iter().all(|u| u.needs_render()));
    for unit in &units {
        let UnitKind::Proxy {
            seg: TimelineSegment::Text(t),
            origin,
        } = &unit.kind
        else {
            panic!("a text window is a trimmed text proxy");
        };
        assert_eq!(*origin, secs(0));
        assert_eq!(t.duration, unit.length(), "each window keeps its length");
    }
    assert_eq!(
        units.iter().fold(secs(0), |acc, u| acc + u.length()),
        secs(20)
    );

    let mut q = video_project();
    q.timeline.tracks[0].segments = vec![TimelineSegment::Adjustment(AdjustmentSegment {
        id: 2,
        duration: secs(20),
        effects: vec![eq_effect()],
    })];
    let units = plan(&q, secs(PROXY_WINDOW_SECS)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(ranges, want, "a 20 s adjustment span is windowed too");
    assert!(
        units
            .iter()
            .all(|u| matches!(u.kind, UnitKind::Span) && u.length() <= secs(PROXY_WINDOW_SECS)),
        "every adjustment window is a bounded composite render"
    );
}

// The focus window renders first, then the nearest remaining windows —
// backward as well as forward, not merely left-to-right.
#[test]
fn the_focus_window_renders_first_then_the_nearest() {
    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![effect_clip(1, 1, secs(0), secs(20))];
    let units = plan(&p, secs(6)).expect("plan");
    // 13 s is in [12,18); [6,12) is 1 s away and [18,20) 5 s away.
    let order = render_order(&units, secs(13));
    assert_eq!(order, vec![2, 1, 3, 0]);
}

#[test]
fn the_focus_boundary_renders_the_starting_unit_first() {
    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![effect_clip(1, 1, secs(0), secs(12))];
    let units = plan(&p, secs(6)).expect("plan");
    // focus == 6 is the half-open start of [6,12), not the end of [0,6).
    let order = render_order(&units, secs(6));
    assert_eq!(order, vec![1, 0]);
}

// A composite span is cut into windows, but a boundary that would land inside
// a transition moves to the transition's end: a longer window, never a partial
// crossfade.
#[test]
fn a_span_window_never_cuts_a_transition() {
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let (low, _) = p
        .add_asset("/media/low.mp4".into(), probe_with_audio("30"))
        .expect("low");
    let (high, _) = p
        .add_asset("/media/high.mp4".into(), probe_with_audio("30"))
        .expect("high");
    // Two audible layers under the top track's material: every window is a
    // `Mix`, so the whole 20 s is one composite span.
    p.timeline.tracks[0].segments = vec![clip(1, low, secs(0), secs(20))];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        clip(2, high, secs(0), secs(5)),
        TimelineSegment::Transition(Transition {
            id: 3,
            dur: secs(2),
            kind: TransitionKind::Dissolve,
            a: TransitionSource::Clip {
                asset: high,
                src_in: secs(0),
                src_out: secs(2),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: high,
                src_in: secs(2),
                src_out: secs(4),
                effects: Vec::new(),
                owner: None,
            },
        }),
        clip(4, high, secs(7), secs(20)),
    ];

    let units = plan(&p, secs(6)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(
        ranges,
        vec![
            // 5..7 crosses the 6 s boundary, so the first window grows to 7.
            (secs(0), secs(7)),
            (secs(7), secs(13)),
            (secs(13), secs(19)),
            (secs(19), secs(20)),
        ]
    );
    assert!(
        units.iter().all(|u| matches!(u.kind, UnitKind::Span)),
        "a mix span renders as a composite"
    );
    assert!(
        !units.iter().any(|u| u.start > secs(0) && u.start < secs(7)),
        "no window boundary falls strictly inside [5,7)"
    );
}

// A retimed clip maps its windows to source time through `source_at`: timeline
// delta × speed. The offset into the trimmed segment is also preserved.
#[test]
fn a_speed_clip_maps_each_window_to_its_source_range() {
    let mut p = video_project();
    let mut seg = effect_clip(1, 1, secs(0), secs(20));
    if let TimelineSegment::Clip(c) = &mut seg {
        c.speed = secs(2);
    }
    p.timeline.tracks[0].segments = vec![seg];

    let units = plan(&p, secs(6)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(ranges, vec![(secs(0), secs(6)), (secs(6), secs(10))]);
    for (unit, want) in units.iter().zip([(0i64, 12i64), (12, 20)]) {
        let UnitKind::Proxy {
            seg: TimelineSegment::Clip(c),
            ..
        } = &unit.kind
        else {
            panic!("a retimed clip window is a proxy");
        };
        assert_eq!(
            (*c.asset_in.numer(), *c.asset_out.numer()),
            (want.0, want.1)
        );
        assert_eq!(c.asset_in.denom(), c.asset_out.denom());
    }
    assert_eq!(
        units.iter().fold(secs(0), |acc, u| acc + u.length()),
        secs(10),
        "speed changes the source span, not the timeline length"
    );
}

// The contract the TUI consumes: with a 1 s test window and the focus at
// 1.5 s, the first ready build is exactly the [1,2) proxy with black on both
// sides; the finished build has all three windows. Real 1 s renders keep this
// close to the production path.
#[test]
fn the_focus_window_is_ready_before_the_rest() {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = write_media(dir.path(), "three.mp4", "3");

    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    p.timeline.tracks[0].segments = vec![effect_clip(1, asset, secs(0), secs(3))];
    let project_path = dir.path().join("nile.json");

    let mut readies: Vec<((Seconds, Seconds), String)> = Vec::new();
    let mut ready = |build: PreviewBuild, range: (Seconds, Seconds)| {
        readies.push((range, build.url));
    };
    let full = build_composite_preview_windowed_len(
        &p,
        &project_path,
        Seconds::new(3, 2),
        secs(1),
        None,
        None,
        &mut |_, _, _| {},
        &mut ready,
    )
    .expect("windowed build");

    assert_eq!(
        readies.iter().map(|(range, _)| *range).collect::<Vec<_>>(),
        vec![(secs(1), secs(2)), (secs(0), secs(1)), (secs(2), secs(3)),],
        "focus window first, then the equally near backward one"
    );
    let (_, first) = &readies[0];
    let entries = edl_entries(first);
    assert_eq!(entries.len(), 3, "three entries: {first}");
    assert!(
        entries[0].0.to_string_lossy().contains("/cache/black/"),
        "the [0,1) placeholder is black: {first}"
    );
    assert!(
        entries[1].0.to_string_lossy().contains("/cache/proxy/"),
        "the [1,2) window is the proxy: {first}"
    );
    assert!(
        entries[2].0.to_string_lossy().contains("/cache/black/"),
        "the [2,3) placeholder is black: {first}"
    );
    for (index, entry) in entries.iter().enumerate() {
        assert_eq!(entry.1, secs(0), "entry {index} starts at zero");
        assert_eq!(entry.2, secs(1), "entry {index} is one second long");
    }
    assert_eq!(
        full.url.matches("/cache/proxy/").count(),
        3,
        "the finished build has all three window proxies: {}",
        full.url
    );
    assert!(full.audio.is_none(), "a video-only timeline has no master");
}

// Another track's cut can split a transition into windows. Each slice must
// seek into the whole-transition proxy (one cached file, two EDL entries),
// never trim the blend or replay its head.
#[test]
fn a_transition_slice_seeks_into_the_whole_proxy() {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = write_media(dir.path(), "one.mp4", "1");

    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let (asset, _) = p.add_asset(media, probe).expect("asset");

    // The lower layer only supplies a cut at 0.2 s; the transition above wins
    // every window, so both windows are slices of the same blend.
    p.timeline.tracks[0].segments = vec![
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::new(1, 5),
        }),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::new(4, 5),
        }),
    ];
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![TimelineSegment::Transition(Transition {
        id: 1,
        dur: secs(1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset,
            src_in: secs(0),
            src_out: secs(1),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    })];
    let project_path = dir.path().join("nile.json");

    let full = build_composite_preview_windowed_len(
        &p,
        &project_path,
        secs(0),
        secs(6),
        None,
        None,
        &mut |_, _, _| {},
        &mut |_, _| {},
    )
    .expect("windowed build");

    let entries = edl_entries(&full.url);
    assert_eq!(entries.len(), 2, "two slices: {}", full.url);
    assert_eq!(
        entries[0].0, entries[1].0,
        "both slices share the whole-transition proxy: {}",
        full.url
    );
    assert_eq!(
        (entries[0].1, entries[0].2),
        (secs(0), Seconds::new(1, 5)),
        "the first slice plays [0,0.2) of the blend"
    );
    assert_eq!(
        (entries[1].1, entries[1].2),
        (Seconds::new(1, 5), Seconds::new(4, 5)),
        "the second seeks to 0.2 s of the same proxy"
    );
}

// A `Mix` window must always sit inside a composite span. If the plan ever
// produces one outside (a `composite_spans` regression), the fallback is a
// planning bug, not black paint.
#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "a mix window is always inside a composite span")]
fn a_mix_window_outside_a_span_is_a_planning_bug() {
    let window = Window {
        start: secs(0),
        end: secs(1),
        kind: WindowKind::Mix,
    };
    let _ = raw_unit(window);
}

// The unit containing the focus is cut into one-second chunks so the first
// playable window lands sooner; the rest keep the six-second window.
#[test]
fn the_focus_unit_is_cut_into_short_chunks() {
    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![effect_clip(1, 1, secs(0), secs(12))];
    let units = plan_focus(&p, secs(6), Some(secs(7)), secs(1)).expect("plan");
    let ranges: Vec<(Seconds, Seconds)> = units.iter().map(|u| (u.start, u.end)).collect();
    assert_eq!(
        ranges,
        vec![
            (secs(0), secs(6)),
            (secs(6), secs(7)),
            (secs(7), secs(8)),
            (secs(8), secs(9)),
            (secs(9), secs(10)),
            (secs(10), secs(11)),
            (secs(11), secs(12)),
        ]
    );
}

// A far seek cancels the stale plan between windows: nothing renders, and the
// caller sees `Cancelled` so it can drop the result instead of showing it.
#[test]
fn a_cancelled_build_renders_nothing() {
    use std::sync::atomic::AtomicBool;

    let dir = tempfile::tempdir().expect("tempdir");
    let media = write_media(dir.path(), "cancel.mp4", "3");

    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    p.timeline.tracks[0].segments = vec![effect_clip(1, asset, secs(0), secs(3))];
    let project_path = dir.path().join("nile.json");

    let cancel = AtomicBool::new(true);
    let mut readies = 0;
    let result = build_composite_preview_windowed_len(
        &p,
        &project_path,
        secs(0),
        secs(1),
        None,
        Some(&cancel),
        &mut |_, _, _| {},
        &mut |_, _| readies += 1,
    );
    assert!(matches!(
        result,
        Err(crate::preview::PreviewError::Cancelled)
    ));
    assert_eq!(readies, 0);
}

// A blend cannot be sliced to one frame; the still skips it and the window
// proxy owns the transition.
#[test]
fn a_playhead_inside_a_blend_is_a_transition() {
    let mut p = video_project();
    p.timeline.tracks[0].segments = vec![TimelineSegment::Transition(Transition {
        id: 1,
        dur: secs(2),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: secs(0),
            src_out: secs(2),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset: 1,
            src_in: secs(2),
            src_out: secs(4),
            effects: Vec::new(),
            owner: None,
        },
    })];
    assert!(crate::preview::in_transition(&p, secs(1)));
    assert!(!crate::preview::in_transition(&p, secs(3)));
}

// A scoped build that renders nothing at the focus must still report that the
// timeline needs a proxy, so the warm scope survives and playback rebuilds
// when it reaches the far effect. The raw focus is handed over immediately.
#[test]
fn a_scoped_build_keeps_needs_proxy_for_a_far_effect() {
    let dir = tempfile::tempdir().expect("tempdir");
    let media = write_media(dir.path(), "scope.mp4", "12");
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    p.timeline.tracks[0].segments = vec![
        clip(1, asset, secs(0), secs(1)),
        TimelineSegment::Gap(TimelineGap { duration: secs(9) }),
        effect_clip(2, asset, secs(10), secs(11)),
    ];
    let project_path = dir.path().join("nile.json");
    let mut readies = Vec::new();
    let build = build_composite_preview_windowed_len(
        &p,
        &project_path,
        secs(0),
        secs(1),
        Some((secs(0), secs(1))),
        None,
        &mut |_, _, _| {},
        &mut |_, range| readies.push(range),
    )
    .expect("scoped build");
    assert!(build.needs_proxy, "the far effect needs a proxy");
    assert_eq!(
        readies,
        vec![(secs(0), secs(10))],
        "the raw focus and the touching gap are announced ready together"
    );
}

// A raw unit's offset is in timeline seconds; the EDL start is source time.
// Raw units are 1× only (`needs_proxy` keeps rates out), where the two agree.
#[test]
fn a_raw_unit_maps_its_offset_through_the_clip() {
    let mut p = video_project();
    let seg = clip(1, 1, secs(1), secs(5));
    p.timeline.video_track_mut().unwrap().segments = vec![seg];

    let window = Window {
        start: secs(0),
        end: secs(1),
        kind: WindowKind::Segment(
            p.timeline.video_track().unwrap().segments[0].clone(),
            secs(1),
        ),
    };
    let ready = raw_unit(window)
        .ready_segment(&p)
        .expect("the raw unit resolves");
    let Segment::Clip { start, length, .. } = ready else {
        panic!("a clip stays a clip");
    };
    assert_eq!(start, secs(2), "1 s past asset_in 1");
    assert_eq!(length, secs(1), "at 1× the EDL span is the window");
}
