use super::*;

#[test]
fn track_labels_number_within_kind() {
    let mut p = asset_project();
    p.timeline.add_track(TrackKind::Audio); // index 1
    p.timeline.add_track(TrackKind::Video); // index 2
    assert_eq!(track_label(&p, 0), "v1");
    assert_eq!(track_label(&p, 1), "a1");
    assert_eq!(track_label(&p, 2), "v2");
}

#[test]
fn track_window_rows_centre_on_the_active_track() {
    assert_eq!(track_window_rows(&[1; 2], 0, 4), (0, 2), "all fit");
    assert_eq!(track_window_rows(&[1; 10], 0, 4), (0, 4));
    assert_eq!(
        track_window_rows(&[1; 10], 9, 4),
        (6, 4),
        "clamped to the end"
    );
    assert_eq!(track_window_rows(&[1; 10], 5, 4), (3, 4), "centred");
    // Audio tracks take two rows, so fewer tracks fit in the same space.
    assert_eq!(track_window_rows(&[2, 2, 1, 1], 0, 5), (0, 3));
    assert_eq!(track_window_rows(&[2, 2, 1, 1], 2, 5), (1, 3));
}

// The panel is sized so every track fits; the bottom panels are dropped
// before a track is hidden. Six short hint lines at 80 columns need the
// panel's full six inner rows.
#[test]
fn panel_heights_show_every_track_when_they_fit() {
    const HINTS: [&str; 6] = ["x"; 6];
    let (tl, keys, msg) = panel_heights(3, 0, 0, 80, 24, &HINTS);
    assert!(tl >= 3 + 3, "3 tracks + marker + borders: {tl}");
    assert_eq!((keys, msg), (8, 3), "bottom panels still fit");
    // It grows with the track count instead of windowing.
    assert!(panel_heights(6, 0, 0, 80, 24, &HINTS).0 > panel_heights(2, 0, 0, 80, 24, &HINTS).0);
    // Too short: the bottom panels go first.
    assert_eq!(panel_heights(6, 0, 0, 80, 14, &HINTS).1, 0);
    assert_eq!(panel_heights(6, 0, 0, 80, 14, &HINTS).2, 0);
    // An active audio track reserves one more row for its waveform.
    assert_eq!(
        panel_heights(2, 0, 1, 80, 24, &HINTS).0,
        panel_heights(2, 0, 0, 80, 24, &HINTS).0 + 1
    );
    // Filmstrips reserve two rows per video track.
    assert_eq!(
        panel_heights(2, 2, 0, 80, 24, &HINTS).0,
        panel_heights(2, 0, 0, 80, 24, &HINTS).0 + 2
    );
    // A sheet that wraps past six rows drops the keys panel, not the lines.
    let long_line = "x".repeat(80);
    let long: [&str; 6] = [long_line.as_str(); 6];
    assert_eq!(panel_heights(3, 0, 0, 40, 24, &long).1, 0);
}
