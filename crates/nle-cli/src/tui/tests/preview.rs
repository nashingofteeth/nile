//! The preview worker's Ready/Done policy: the monitor loads the playhead's
//! window early (and only that window) while the rest of the timeline renders.

use super::super::croc::CrocAct;
use super::super::jobs::{PreviewMsg, ensure_preview_scope, scope_needs_rebuild, start_preview};
use super::*;
use nle_core::{Armed, Project};
use std::time::Instant;

#[test]
fn start_preview_skips_an_empty_timeline_without_a_failure_notice() {
    let mut app = App::new(Project::new(), temp_project_path("empty-preview"));
    app.preview_enabled = true;
    app.last_preview = Some("edl://stale".into());
    app.preview_ready = vec![(0.0, 1.0)];
    start_preview(&mut app);
    assert!(app.preview.is_none(), "no failing build is spawned");
    assert!(app.preview_progress.is_none());
    assert!(
        app.message.is_empty(),
        "an empty timeline is not an error: {}",
        app.message
    );
    assert!(app.last_preview.is_none(), "stale preview state is cleared");
    assert!(app.preview_ready.is_empty());
}

// The worker's progress and completion: the EDL loads at the playhead in
// force when it lands, and the indicator clears.
#[test]
fn poll_preview_loads_the_built_edl() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.preview_progress = Some(PreviewProgress::default());

    tx.send(PreviewMsg::Progress {
        done: 1,
        total: 2,
        frac: 0.25,
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        app.preview_progress,
        Some(PreviewProgress {
            done: 1,
            total: 2,
            frac: 0.25
        })
    );
    assert!(app.preview.is_some());

    app.playhead = 1.5;
    tx.send(PreviewMsg::Done(Ok("edl://built".into()))).unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![Call::Load("edl://built".into(), Some(1.5))]
    );
    assert!(app.preview.is_none() && app.preview_progress.is_none());
}

// A window that finishes while the rest of the span renders may already load
// the monitor: the playhead is inside it, so playback continues on a complete
// (if partly black) EDL instead of the old picture.
#[test]
fn a_ready_preview_loads_before_the_build_finishes() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;
    app.paused = false;
    tx.send(PreviewMsg::Ready {
        build: "edl://focus".into(),
        range: (1.0, 2.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![Call::Load("edl://focus".into(), Some(1.5))]
    );
    assert!(app.preview.is_some(), "the build keeps running");
}

#[test]
fn a_new_ready_edl_drops_old_ready_ranges() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;
    app.preview_ready = vec![(2.0, 3.0)];
    app.preview_pending_ready = vec![(2.0, 3.0)];
    app.preview_pending_fresh = true;
    tx.send(PreviewMsg::Ready {
        build: "edl://second".into(),
        range: (1.0, 2.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        app.preview_ready,
        vec![(1.0, 2.0)],
        "the new EDL's ready ranges replace the old build's, not merge with them"
    );
}

// A window behind/ahead of the playhead must not restart playback: only the
// playhead's own window swaps the EDL. The final build still lands normally.
#[test]
fn a_ready_window_elsewhere_does_not_interrupt_playback() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;
    app.paused = false;
    tx.send(PreviewMsg::Ready {
        build: "edl://later".into(),
        range: (2.0, 3.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert!(fake.calls().is_empty(), "playback is not interrupted");

    tx.send(PreviewMsg::Done(Ok("edl://full".into()))).unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![Call::Load("edl://full".into(), Some(1.5))]
    );
}

// Paused is not a reason to reload every window: the playhead still gates the
// swap. A paused monitor loads the focus window once, then the full build.
#[test]
fn a_paused_monitor_does_not_reload_every_ready_window() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;
    app.paused = true;
    for (build, range) in [
        ("edl://focus", (1.0, 2.0)),
        ("edl://back", (0.0, 1.0)),
        ("edl://ahead", (2.0, 3.0)),
    ] {
        tx.send(PreviewMsg::Ready {
            build: build.into(),
            range,
        })
        .unwrap();
    }
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![Call::Load("edl://focus".into(), Some(1.5))],
        "only the playhead's window loads, even while paused"
    );

    tx.send(PreviewMsg::Done(Ok("edl://full".into()))).unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![
            Call::Load("edl://focus".into(), Some(1.5)),
            Call::Load("edl://full".into(), Some(1.5)),
        ]
    );
}

// A Ready that arrives after a newer edit is stale like a Done: the queued
// rebuild owns the monitor.

// The pool owns the monitor; a timeline window must not replace the asset.
#[test]
fn a_ready_while_the_pool_owns_the_monitor_is_ignored() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    open_pool_mode(&mut app, 0);
    app.playhead = 1.5;
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Ready {
        build: "edl://timeline".into(),
        range: (1.0, 2.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert!(fake.calls().is_empty(), "the pool asset stays");
}

// Extend mode owns the monitor through its material preview; a timeline
// window must not replace that picture either.
#[test]
fn a_ready_in_extend_mode_is_ignored() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: Armed::Clip { id: 1, head: false },
        edge_pos: 3.0,
        ripple: false,
        lo: 0.0,
        hi: Some(9.0),
        mat: None,
        preview_off: Seconds::from_integer(-1),
        preview_speed: Seconds::from_integer(1),
    });
    app.playhead = 1.5;
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Ready {
        build: "edl://timeline".into(),
        range: (1.0, 2.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert!(fake.calls().is_empty(), "the material preview stays");
}

// A pool/extend hand-off sets `pending_pause`; a Ready load applies it but
// leaves it for Done, which still owns the final full build.
#[test]
fn a_ready_applies_pending_pause_and_done_still_takes_it() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;
    app.paused = false;
    app.pending_pause = Some(true);
    tx.send(PreviewMsg::Ready {
        build: "edl://focus".into(),
        range: (1.0, 2.0),
    })
    .unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![
            Call::Load("edl://focus".into(), Some(1.5)),
            Call::SetPause(true),
        ]
    );
    assert_eq!(app.pending_pause, Some(true), "Done still owns the pause");

    tx.send(PreviewMsg::Done(Ok("edl://full".into()))).unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(
        fake.calls(),
        vec![
            Call::Load("edl://focus".into(), Some(1.5)),
            Call::SetPause(true),
            Call::Load("edl://full".into(), Some(1.5)),
            Call::SetPause(true),
        ]
    );
    assert_eq!(app.pending_pause, None);
}

// A build that finishes after a newer edit is discarded — its EDL is
// stale — and the queued build starts instead.

// A monitor failure must not erase what happened to the timeline: the
// notice is kept and the reason appended.
#[test]
fn a_preview_failure_keeps_the_edit_notice() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.set_message("effect on clip #1");
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Err("boom".into()))).unwrap();
    poll_preview(&mut app, &fake);
    assert_eq!(app.message, "effect on clip #1 — preview failed: boom");
    assert_eq!(app.croc.act(), CrocAct::Hiss, "a hard failure hisses");
    assert!(app.preview.is_none());
}

// Extend mode owns the monitor the same way (over the material preview,
// whose clock is translated through `preview_off`): a timeline build
// that finishes mid-session must not replace that picture — and its
// landing through `sync`'s `t + preview_off` would move the playhead
// off by the preview origin while playing.
#[test]
fn a_preview_finishing_in_extend_mode_does_not_steal_the_monitor() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.mode = Mode::Extend(ExtendState {
        track: 0,
        armed: Armed::Clip { id: 1, head: false },
        edge_pos: 3.0,
        ripple: false,
        lo: 0.0,
        hi: Some(9.0),
        mat: None,
        preview_off: Seconds::from_integer(-1),
        preview_speed: Seconds::from_integer(1),
    });
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Ok("edl://timeline".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert!(fake.calls().is_empty(), "the material preview stays");
    assert!(app.preview.is_none(), "the build is not queued to restart");
}

// Seeking while the monitor is still showing the pooled file / material
// preview (mode Normal, EDL not landed) moves the landing: mpv applies
// the seek to the file being loaded, and the wait must end at the
// position the user chose, not the one they left.
#[test]
fn a_seek_during_a_handoff_moves_the_landing() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.loaded = true; // a file is on the monitor (the pooled one)
    app.pool_on_monitor = true;
    app.pool_handoff = Some(1.0);
    app.seek_to(&fake, 2.5);
    assert_eq!(app.pool_handoff, Some(2.5));
    assert_eq!(app.playhead, 2.5);
    assert!(app.pool_on_monitor, "still waiting for the EDL to land");

    // Relative seeks are seeks too: the first post-seek report is the
    // moved position, so the wait must end there (otherwise a small nudge
    // snaps back within tolerance, a large one never lands at all).
    app.pool_handoff = Some(2.5);
    app.seek_rel(&fake, 1.0);
    assert_eq!(app.playhead, 3.5);
    assert_eq!(app.pool_handoff, Some(3.5));
    app.seek_rel(&fake, -0.5);
    assert_eq!(app.pool_handoff, Some(3.0));
}

// A failed rebuild during a monitor hand-off must give the hand-off up:
// the timeline EDL will never land, and leaving `pool_on_monitor` set
// would have the playhead ignore mpv for the rest of the session.
#[test]
fn a_failed_handoff_gives_the_hand_off_up() {
    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("t"));
    app.set_message("timeline");
    app.pool_on_monitor = true;
    app.pool_handoff = Some(2.0);
    let (tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    tx.send(PreviewMsg::Done(Err("ffmpeg: no such file".into())))
        .unwrap();
    poll_preview(&mut app, &fake);
    assert!(!app.pool_on_monitor, "the playhead must follow again");
    assert_eq!(app.pool_handoff, None);
    assert_eq!(
        app.message,
        "timeline — preview failed: ffmpeg: no such file"
    );
    assert_eq!(app.croc.act(), CrocAct::Hiss, "a hard failure hisses");
}

#[test]
fn media_title_follows_clip_under_playhead() {
    let fake = FakeMpv::new();
    let mut p = asset_project();
    let (blue, _) = p
        .add_asset(
            "/media/blue.mp4".into(),
            nle_core::testing::probe_video("10"),
        )
        .expect("second asset");
    for seg in &mut p.timeline.video_track_mut().unwrap().segments {
        if let TimelineSegment::Clip(clip) = seg
            && clip.id == 2
        {
            clip.asset = blue;
        }
    }
    let app = App::new(p, temp_project_path("media-title"));
    let mut last = None;

    crate::tui::run::sync_media_title(&app.project, 1.0, 0, &mut last, &fake);
    assert_eq!(fake.calls(), vec![Call::SetTitle("red.mp4 — nile".into())]);

    // Same clip: the cached title is not re-sent.
    crate::tui::run::sync_media_title(&app.project, 2.0, 0, &mut last, &fake);
    assert_eq!(fake.calls().len(), 1, "an unchanged title is cached");

    // A different asset changes the title.
    crate::tui::run::sync_media_title(&app.project, 5.5, 0, &mut last, &fake);
    assert_eq!(
        fake.calls().last(),
        Some(&Call::SetTitle("blue.mp4 — nile".into())),
        "the title follows the second asset, not the first"
    );

    // Gap: gap title; then the clip again after the gap.
    crate::tui::run::sync_media_title(&app.project, 4.0, 0, &mut last, &fake);
    assert_eq!(
        fake.calls().last(),
        Some(&Call::SetTitle("gap — nile".into()))
    );
    crate::tui::run::sync_media_title(&app.project, 5.5, 0, &mut last, &fake);
    assert_eq!(
        fake.calls().last(),
        Some(&Call::SetTitle("blue.mp4 — nile".into()))
    );
}

#[test]
fn the_warmed_scope_rebuilds_before_its_edge() {
    let scope = (2.0, 9.0);
    assert!(!scope_needs_rebuild(scope, 3.0));
    assert!(!scope_needs_rebuild(scope, 5.9));
    assert!(scope_needs_rebuild(scope, 6.1), "the rebuild margin");
    assert!(scope_needs_rebuild(scope, 1.9), "behind the warm range");
}

// A finished proxy build must leave the raw/gap windows ready too: they never
// render, so if the worker omits their Ready ranges a paused playhead on a raw
// clip looks uncovered and triggers a still/stream fallback.
#[test]
fn a_finished_proxy_build_leaves_raw_windows_ready() {
    use super::super::jobs::{PreviewJob, PreviewMsg, still_target};
    use nle_core::VideoSettings;
    use nle_core::timeline::Effect;

    let dir = tempfile::tempdir().expect("tempdir");
    let media = dir.path().join("raw-and-effect.mp4");
    let status = std::process::Command::new("ffmpeg")
        .args([
            "-v",
            "error",
            "-y",
            "-f",
            "lavfi",
            "-i",
            "color=c=red:s=320x240:r=30:d=3",
            "-c:v",
            "libx264",
            "-preset",
            "ultrafast",
            "-pix_fmt",
            "yuv420p",
            "-an",
        ])
        .arg(&media)
        .status()
        .expect("ffmpeg");
    assert!(status.success(), "generate test media");

    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 240,
    });
    let probe = nle_ffmpeg::probe(&media).expect("probe");
    let (asset, _) = p.add_asset(media, probe).expect("asset");
    let clip = |id, src_in: i64, src_out: i64, effects| {
        TimelineSegment::Clip(nle_core::Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(src_in),
            asset_out: Seconds::from_integer(src_out),
            speed: Seconds::from_integer(1),
            effects,
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![
        clip(1, 0, 1, Vec::new()),
        clip(2, 1, 2, vec![Effect::eq(0.1, 1.0, 1.0)]),
        TimelineSegment::Gap(TimelineGap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let project_path = dir.path().join("nile.json");
    let (tx, rx) = std::sync::mpsc::channel();
    let mut app = App::new(p.clone(), project_path.clone());
    app.preview = Some(PreviewJob::for_test(rx));
    app.playhead = 1.5;

    let ready_tx = tx.clone();
    let mut ready = move |build: crate::preview::PreviewBuild, range: (Seconds, Seconds)| {
        let _ = ready_tx.send(PreviewMsg::Ready {
            build,
            range: (secs_f64(&range.0), secs_f64(&range.1)),
        });
    };
    let result = crate::preview::build_composite_preview_windowed_cancel(
        &p,
        &project_path,
        Seconds::new(3, 2),
        Some((Seconds::from_integer(0), Seconds::from_integer(3))),
        None,
        &mut |_, _, _| {},
        &mut ready,
    )
    .map_err(|e| e.to_string());
    tx.send(PreviewMsg::Done(result)).unwrap();

    let fake = FakeMpv::new();
    poll_preview(&mut app, &fake);
    for at in [0.5, 1.5, 2.5] {
        assert!(
            app.preview_ready
                .iter()
                .any(|(start, end)| at >= *start && at < *end),
            "raw, gap and rendered windows together cover {at}: {:?}",
            app.preview_ready
        );
    }

    app.playhead = 0.5;
    app.paused = true;
    app.stream_enabled = true;
    assert!(!app.needs_stream(), "raw playback needs no mid-clip stream");
    assert_eq!(still_target(&app), None, "a raw window is not a still gap");
    app.playhead = 2.5;
    assert!(!app.needs_stream(), "a gap window is covered too");
    assert_eq!(still_target(&app), None, "a gap window needs no still");
}

#[test]
fn play_streams_only_when_a_proxy_and_an_edl_exist() {
    let mut app = App::new(asset_project(), temp_project_path("stream-ready"));
    app.stream_enabled = true;
    assert!(!app.needs_stream(), "no proxy render yet");
    app.preview_needs_proxy = true;
    assert!(!app.needs_stream(), "no cached EDL to seek back to");
    app.last_preview = Some(crate::preview::PreviewBuild::from("edl://"));
    assert!(
        app.needs_stream(),
        "the playhead is outside every ready window"
    );
    app.preview_ready = vec![(0.0, 5.0)];
    app.playhead = 2.0;
    assert!(
        !app.needs_stream(),
        "a ready window plays the EDL frame-exactly, no stream"
    );
    app.playhead = 6.0;
    assert!(app.needs_stream(), "past the ready window the EDL is black");
    app.stream_enabled = false;
    assert!(!app.needs_stream(), "--no-stream wins");
}

/// A finished still loads paused at the playhead it was rendered for.
#[test]
fn a_finished_still_loads_paused_at_the_playhead() {
    use super::super::jobs::{StillJob, poll_still};

    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("still-load"));
    app.paused = true;
    app.preview_needs_proxy = true;
    app.playhead = 2.0;
    let (tx, rx) = std::sync::mpsc::channel();
    app.still = Some(StillJob { rx, at: 2.0 });
    tx.send(Some(std::path::PathBuf::from("/cache/still/x.png")))
        .unwrap();
    poll_still(&mut app, &fake);
    assert!(app.still_on_monitor);
    assert!(app.still.is_none());
    let calls = fake.calls();
    assert!(
        calls
            .iter()
            .any(|call| matches!(call, Call::Load(url, _) if url.ends_with("x.png"))),
        "{calls:?}"
    );
    assert!(
        calls
            .iter()
            .any(|call| matches!(call, Call::SetPause(true))),
        "{calls:?}"
    );
}

#[test]
fn a_still_is_wanted_only_for_an_uncovered_paused_playhead() {
    use super::super::jobs::still_target;

    let mut app = App::new(asset_project(), temp_project_path("still-target"));
    app.stream_enabled = true;
    app.preview_needs_proxy = true;
    app.paused = true;
    app.playhead = 2.0;
    app.preview_ready = vec![(0.0, 5.0)];
    assert_eq!(still_target(&app), None, "inside a rendered window");

    app.preview_ready = vec![(0.0, 1.0)];
    assert_eq!(still_target(&app), Some(2.0), "outside every window");

    app.paused = false;
    assert_eq!(still_target(&app), None, "playing hands off to the stream");

    app.paused = true;
    app.still_on_monitor = true;
    app.still_at = Some(2.0);
    assert_eq!(still_target(&app), None, "already showing this still");

    app.still_on_monitor = false;
    app.still_tried = Some(2.0);
    assert_eq!(
        still_target(&app),
        None,
        "a failed attempt does not respawn"
    );
    app.playhead = 3.0;
    assert_eq!(still_target(&app), Some(3.0), "moving retries");

    // A cold build (nothing rendered yet) shows a still once it has run past
    // the grace period, so the monitor is not black while the first window
    // renders; a build that just started gets a moment first.
    app.preview_needs_proxy = true;
    app.preview_ready.clear();
    app.still_tried = None;
    let (_tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob {
        rx,
        cancel: Default::default(),
        started: Instant::now() - std::time::Duration::from_millis(500),
    });
    assert_eq!(still_target(&app), Some(3.0), "cold build past the grace");
    let (_tx, rx) = std::sync::mpsc::channel();
    app.preview = Some(PreviewJob::for_test(rx));
    assert_eq!(
        still_target(&app),
        None,
        "a fresh build gets a moment even when the timeline needs a proxy"
    );
}

/// A build that needed no proxy has already loaded the EDL; a late still must
/// not replace it with a single frame.
#[test]
fn a_still_does_not_cover_a_finished_no_proxy_build() {
    use super::super::jobs::{StillJob, poll_still};

    let fake = FakeMpv::new();
    let mut app = App::new(asset_project(), temp_project_path("still-no-proxy"));
    app.paused = true;
    app.preview = None;
    app.preview_needs_proxy = false;
    app.playhead = 2.0;
    let (tx, rx) = std::sync::mpsc::channel();
    app.still = Some(StillJob { rx, at: 2.0 });
    tx.send(Some(std::path::PathBuf::from("/cache/still/x.png")))
        .unwrap();
    poll_still(&mut app, &fake);
    assert!(fake.calls().is_empty(), "the EDL stays");
    assert!(!app.still_on_monitor);
}

#[test]
fn a_still_is_not_the_end_of_the_sequence() {
    let mut app = App::new(project(), temp_project_path("still-eof"));
    app.still_on_monitor = true;
    app.sync(&PlaybackState {
        eof: true,
        paused: true,
        file_loaded: true,
        ..Default::default()
    });
    assert!(!app.eof, "a one-frame PNG is not the sequence's end");

    app.still_on_monitor = false;
    app.sync(&PlaybackState {
        eof: true,
        paused: true,
        file_loaded: true,
        ..Default::default()
    });
    assert!(app.eof);
}

/// A one-frame still cannot cut a blend; the window proxy owns the crossfade.
#[test]
fn a_still_skips_a_blend() {
    use super::super::jobs::still_target;
    use nle_core::timeline::{
        Segment as TimelineSegment, Transition, TransitionKind, TransitionSource,
    };

    let mut p = asset_project();
    p.timeline.tracks[0].segments = vec![TimelineSegment::Transition(Transition {
        id: 1,
        dur: Seconds::new(2, 1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: Seconds::from_integer(0),
            src_out: Seconds::from_integer(2),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Clip {
            asset: 1,
            src_in: Seconds::from_integer(2),
            src_out: Seconds::from_integer(4),
            effects: Vec::new(),
            owner: None,
        },
    })];
    let mut app = App::new(p, temp_project_path("still-blend"));
    app.stream_enabled = true;
    app.preview_needs_proxy = true;
    app.paused = true;
    app.playhead = 1.0;
    assert_eq!(still_target(&app), None, "the blend is not a still target");
}

#[test]
fn ensure_preview_scope_rebuilds_when_playback_leaves_the_warm_scope() {
    let mut app = App::new(Project::new(), temp_project_path("scope-rebuild"));
    app.preview_enabled = true;
    app.preview_scope = Some((0.0, 5.0));
    app.playhead = 1.0;
    ensure_preview_scope(&mut app);
    assert_eq!(
        app.preview_scope,
        Some((0.0, 5.0)),
        "inside the scope no rebuild starts"
    );
    app.playhead = 4.0; // inside the 3 s rebuild margin at the edge
    ensure_preview_scope(&mut app);
    assert_eq!(
        app.preview_scope, None,
        "leaving the scope calls start_preview (empty timeline clears it)"
    );
}

#[test]
fn a_new_preview_cancels_the_stale_build() {
    let mut app = App::new(Project::new(), temp_project_path("preview-cancel"));
    app.preview_enabled = true;
    let (_tx, rx) = std::sync::mpsc::channel();
    let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    app.preview = Some(PreviewJob {
        rx,
        cancel: std::sync::Arc::clone(&cancel),
        started: Instant::now(),
    });
    start_preview(&mut app);
    assert!(
        cancel.load(std::sync::atomic::Ordering::Relaxed),
        "the stale build is cancelled before the new scope starts"
    );
    assert!(
        app.preview.is_none(),
        "the empty timeline starts no new job"
    );
}

// A transition inside a nested child is flattened for still safety too: a
// paused still must not try to slice a crossfade.
#[test]
fn a_nested_child_transition_blocks_the_still() {
    use super::super::jobs::still_target;
    use nle_core::timeline::{
        Clip as TimelineClip, NestedSequence, Segment, Track, TrackKind, Transition,
        TransitionKind, TransitionSource,
    };
    let secs = Seconds::from_integer;
    let mut p = asset_project();
    let fps = p.fps;
    let video = p.video.clone();
    let asset = p.media[0].id;
    let child = p.add_sequence("Child", fps, video).expect("child");
    let clip = |id, start: Seconds, end: Seconds| {
        Segment::Clip(TimelineClip {
            id,
            asset,
            asset_in: start,
            asset_out: end,
            speed: secs(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.sequence_mut(child).unwrap().timeline.tracks = vec![Track::with_segments(
        TrackKind::Video,
        vec![
            clip(1, secs(0), secs(2)),
            Segment::Transition(Transition {
                id: 2,
                dur: secs(1),
                kind: TransitionKind::Dissolve,
                a: TransitionSource::Clip {
                    asset,
                    src_in: secs(2),
                    src_out: secs(3),
                    effects: Vec::new(),
                    owner: None,
                },
                b: TransitionSource::Clip {
                    asset,
                    src_in: secs(1),
                    src_out: secs(2),
                    effects: Vec::new(),
                    owner: None,
                },
            }),
            clip(3, secs(2), secs(4)),
        ],
    )];
    p.timeline.tracks[0].segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        child,
        secs(0),
        secs(5),
    ))];

    assert!(crate::preview::in_transition(&p, Seconds::new(5, 2)));
    assert!(!crate::preview::in_transition(&p, secs(1)));

    let mut app = App::new(p, temp_project_path("nested-transition-still"));
    app.paused = true;
    app.stream_enabled = true;
    app.preview_needs_proxy = true;
    app.playhead = 2.5;
    assert_eq!(
        still_target(&app),
        None,
        "a nested crossfade is owned by the window proxy, not a still"
    );
}
