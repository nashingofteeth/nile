use super::*;

#[test]
fn track_command_adds_mutes_and_removes() {
    let path = std::env::temp_dir().join(format!(
        "nle-track-command-test-{}.json",
        std::process::id()
    ));
    asset_project().save(&path).unwrap();
    let mut app = App::new(asset_project(), path.clone());
    assert!(cmd(&mut app, "track add audio").contains("a1"));
    assert_eq!(app.project.timeline.tracks.len(), 2);
    assert_eq!(app.active_track, 1, "the new track becomes active");
    assert!(cmd(&mut app, "track mute 2").contains("muted"));
    assert!(app.project.timeline.track(1).unwrap().muted);
    assert!(cmd(&mut app, "track sync 2 off").contains("sync off"));
    assert!(!app.project.timeline.track(1).unwrap().sync);
    assert!(cmd(&mut app, "track sync 2 on").contains("synced"));
    assert!(app.project.timeline.track(1).unwrap().sync);
    assert!(cmd(&mut app, "track sync 1 off").contains("master"));
    // Refuses to remove the only video track…
    assert!(cmd(&mut app, "track rm 1").contains("only video"));
    // …but removes the empty audio track.
    assert!(cmd(&mut app, "track rm 2").contains("removed"));
    assert_eq!(app.project.timeline.tracks.len(), 1);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}

// `:track rm N` takes the track's clips with it (no "empty it first").
#[test]
fn track_rm_deletes_a_nonempty_track_with_its_clips() {
    let path = std::env::temp_dir().join(format!(
        "nle-track-rm-nonempty-test-{}.json",
        std::process::id()
    ));
    let mut p = asset_project();
    let audio_probe = nle_core::testing::Probe::new()
        .duration("10")
        .audio_only()
        .format("m4a")
        .build();
    let (audio, _) = p
        .add_asset("/media/mic.m4a".into(), audio_probe)
        .expect("audio asset");
    let ai = p.timeline.add_track(TrackKind::Audio);
    p.timeline
        .track_mut(ai)
        .unwrap()
        .segments
        .push(TimelineSegment::Clip(nle_core::Clip::new(
            9,
            audio,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )));
    p.save(&path).unwrap();
    let mut app = App::new(p, path.clone());
    let msg = cmd(&mut app, "track rm 2");
    assert!(msg.contains("removed") && msg.contains("1 clip"), "{msg}");
    assert_eq!(app.project.timeline.tracks.len(), 1);
    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(nle_core::Histories::sidecar_path(&path));
}
