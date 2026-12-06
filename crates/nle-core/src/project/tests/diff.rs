use super::*;

#[test]
fn project_diff_reports_tracks_assets_and_sequences() {
    let before = sample_project();
    let mut after = before.clone();
    after.timeline.video_track_mut().unwrap().segments.pop();
    let diff = before.diff(&after);
    assert_eq!(diff.sequences.len(), 1);
    assert_eq!(diff.sequences[0].id, 1);
    let track = &diff.sequences[0].tracks[0];
    assert_eq!(track.index, 0);
    assert_eq!(track.before_segments, 2);
    assert_eq!(track.after_segments, 1);
    assert!(track.segments_changed);
    assert!(!diff.is_empty());

    let mut after = before.clone();
    let (asset, _) = after
        .add_asset(
            "/media/new.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let diff = before.diff(&after);
    assert_eq!(diff.assets_added, vec![asset]);
    assert!(
        diff.sequences.is_empty(),
        "the pool edit touched no timeline"
    );

    let mut with_sequence = before.clone();
    let id = with_sequence.add_sequence("Second", None, None).unwrap();
    let diff = before.diff(&with_sequence);
    assert_eq!(diff.sequences_added, vec![id]);
}

#[test]
fn project_diff_reports_audio_settings() {
    let before = sample_project();
    let mut after = before.clone();
    after.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    let diff = before.diff(&after);
    assert_eq!(diff.sequences.len(), 1);
    assert!(
        diff.sequences[0].settings_changed,
        "audio post is a sequence setting"
    );
    assert!(diff.sequences[0].tracks.is_empty());
    assert!(!diff.is_empty());
}

#[test]
fn project_diff_reports_fit() {
    let before = sample_project();
    let mut after = before.clone();
    after.fit = crate::Fit::Cover;
    let diff = before.diff(&after);
    assert!(
        diff.sequences[0].settings_changed,
        "fit is a sequence setting"
    );
    assert!(diff.sequences[0].tracks.is_empty());
}

#[test]
fn project_diff_reports_the_audio_source() {
    let before = sample_project();
    let mut after = before.clone();
    after.audio_source = AudioSource::Tracks;
    let diff = before.diff(&after);
    assert!(diff.sequences[0].settings_changed);
}
