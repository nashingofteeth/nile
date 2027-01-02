use super::*;
use nle_store::prelude::*;

// `nile show` names a clip's effects, in the order the export applies
// them, so a shell-only session can see what is on a clip.
#[test]
fn show_report_names_a_clips_effects() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::media::RawProbe::default(),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: vec![
            nle_core::timeline::Effect::eq(0.0, 1.0, 1.0),
            nle_core::timeline::Effect::lut("/luts/warm.cube".into()),
        ],
        link: None,
    })];
    let report = show_report(&p);
    assert!(report.contains("· fx: eq, lut"), "{report}");
}

/// The model counts tracks from 0; the message must speak the number
/// you typed (1-based, like `v1`/`a1`).
#[test]
fn track_errors_report_the_number_you_typed() {
    let dir = std::env::temp_dir().join(format!("nle-tracknum-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.json");
    Project::new().save(&path).unwrap();

    let err = run_cli_action(&path, &Action::TrackMute { track: 4 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("#5"), "mute track 5 → {err}");
    let err = run_cli_action(&path, &Action::TrackRm { track: 9 })
        .unwrap_err()
        .to_string();
    assert!(err.contains("#10"), "rm track 10 → {err}");
}

/// Track numbers are 1-based everywhere; `0` is not a track (it used
/// to silently mean "track 1" in `add` and `edl`).
#[test]
fn track_numbers_are_one_based() {
    let dir = std::env::temp_dir().join(format!("nle-track0-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.json");
    Project::new().save(&path).unwrap();

    let err = cmd_edl(&path, Some(0), None).unwrap_err().to_string();
    assert!(err.contains("1-based"), "{err}");
    let err = cmd_add(&path, Path::new("nope.mp4"), 0, None, None, None, false)
        .unwrap_err()
        .to_string();
    assert!(err.contains("1-based"), "{err}");
    // …and the valid paths still work (the composite has nothing to play
    // on an empty timeline either).
    assert!(
        cmd_edl(&path, Some(1), None).is_err(),
        "an empty timeline has no EDL"
    );
    assert!(
        cmd_edl(&path, None, None).is_err(),
        "an empty timeline has no EDL"
    );
}

/// `nile seek` stores a snapped, clamped playhead — the TUI opens there.
#[test]
fn seek_stores_a_clamped_playhead() {
    let dir = std::env::temp_dir().join(format!("nle-seek-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.json");
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset(PathBuf::from("/media/red.mp4"), RawProbe::default())
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    p.save(&path).unwrap();

    cmd_seek(&path, Some("2")).unwrap();
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::from_integer(2)
    );
    // Past the end clamps onto the last frame: 4 s spans [0, 4), so the
    // final frame is 119/30, not the 4 s boundary.
    cmd_seek(&path, Some("99")).unwrap();
    assert_eq!(
        Project::load(&path).unwrap().playhead,
        Seconds::new(119, 30)
    );
    // …and an off-grid request snaps to a frame (1.02 s @ 30 = f30.6).
    cmd_seek(&path, Some("1.02")).unwrap();
    assert_eq!(Project::load(&path).unwrap().playhead, Seconds::new(31, 30));
}

#[test]
fn cli_edits_go_through_the_undo_history() {
    let dir = std::env::temp_dir().join(format!("nle-cli-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.json");
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset(PathBuf::from("/media/red.mp4"), RawProbe::default())
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        a,
        Seconds::from_integer(0),
        Seconds::from_integer(4),
    ))];
    p.save(&path).unwrap();

    run_cli_action(&path, &Action::Split { track: 0, at: 2.0 }).unwrap();
    assert_eq!(
        Project::load(&path)
            .unwrap()
            .timeline
            .video_track()
            .unwrap()
            .segments
            .len(),
        2
    );
    run_cli_action(&path, &Action::Undo {}).unwrap();
    let after = Project::load(&path).unwrap();
    assert_eq!(
        after.timeline.video_track().unwrap().segments.len(),
        1,
        "undo restores the pre-split timeline"
    );
    run_cli_action(&path, &Action::Redo {}).unwrap();
    assert_eq!(
        Project::load(&path)
            .unwrap()
            .timeline
            .video_track()
            .unwrap()
            .segments
            .len(),
        2,
        "redo reapplies it"
    );
}

#[test]
fn show_report_header_counts_text_segments() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Text(nle_core::timeline::TextSegment {
            id: 1,
            duration: Seconds::from_integer(1),
            text: "Title".into(),
            style: nle_core::timeline::TextStyle::default(),
        })];
    let report = show_report(&p);
    assert!(report.contains("0 clip(s) + 1 text · 1 s"), "{report}");
}

#[test]
fn show_report_shows_keyed_effect_counts_and_parameters() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (a, _) = p
        .add_asset(
            "/media/red.mp4".into(),
            nle_core::media::RawProbe::default(),
        )
        .expect("asset");
    let mut eq = nle_core::timeline::Effect::eq(0.0, 1.0, 1.0);
    if let nle_core::timeline::Effect::Eq { keys, .. } = &mut eq {
        keys.push(nle_core::timeline::EqKey::new(
            Seconds::from_integer(1),
            nle_core::timeline::Ease::Linear,
            nle_core::timeline::EqParams {
                brightness: 0.5,
                contrast: 1.0,
                saturation: 1.0,
                temperature: 6500.0,
                tint: 0.0,
                highlights: 0.0,
                shadows: 0.0,
            },
        ));
    }
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip {
        id: 1,
        asset: a,
        asset_in: Seconds::from_integer(0),
        asset_out: Seconds::from_integer(2),
        speed: Seconds::from_integer(1),
        effects: vec![
            eq,
            nle_core::timeline::Effect::lut("/luts/warm.cube".into()),
        ],
        link: None,
    })];
    let report = show_report(&p);
    assert!(
        report.contains("eq (b 0 · c 1 · s 1 · 1 key(s)), lut"),
        "{report}"
    );
}

#[test]
fn cli_index_is_one_based_and_refuses_zero() {
    assert_eq!(crate::cmd::cli_index(1, "--track"), Ok(0));
    assert_eq!(crate::cmd::cli_index(2, "--track"), Ok(1));
    assert!(
        crate::cmd::cli_index(0, "--track")
            .unwrap_err()
            .contains("1-based")
    );
}

#[test]
fn cli_clip_ids_refuse_zero_and_the_reserved_ceiling() {
    for argv in [
        vec!["nile", "remove", "0"],
        vec!["nile", "speed", "0", "100"],
        vec!["nile", "remove", "4294967295"],
        vec!["nile", "speed", "4294967295", "100"],
    ] {
        let full: Vec<std::ffi::OsString> = argv.iter().map(std::ffi::OsString::from).collect();
        let cli = Cli::try_parse_from(full.clone()).expect("clap parses");
        assert!(catalog_action(&cli, &full).is_err(), "{argv:?} must refuse");
    }
}

#[test]
fn show_report_counts_nested_spans_without_recursing_into_children() {
    use nle_core::timeline::NestedSequence;
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), RawProbe::default())
        .unwrap();
    let video = p.video.clone();
    let child = p.add_sequence("Child", p.fps, video).unwrap();
    p.sequence_mut(child).unwrap().timeline.tracks[0].segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    p.timeline.tracks[0].segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(1),
        )),
        Segment::Sequence(NestedSequence::new(
            5,
            child,
            Seconds::from_integer(1),
            Seconds::from_integer(3),
        )),
    ];
    let report = show_report(&p);
    assert!(
        report.contains("1 clip(s) + 1 nested · 3 s"),
        "direct material plus nested span count: {report}"
    );
    assert!(
        report.contains("nested sequence #5 1–3")
            && report.contains(&format!("(seq #{child} 1–3)")),
        "nested line names the segment window and child window: {report}"
    );
    assert_eq!(report.matches("nested sequence #").count(), 1);
}
