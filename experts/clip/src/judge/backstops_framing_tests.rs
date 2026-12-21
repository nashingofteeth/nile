use super::*;

#[test]
fn speaker_activity_keeps_speech_and_visible_work_when_brightness_reangles() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| {
                let mut row = mouth_frame(1, t as f64, Some(14.0), None);
                row.luma3 = Some(if t % 2 == 0 {
                    [30.0, 100.0, 30.0]
                } else {
                    [100.0, 30.0, 100.0]
                });
                row
            })
            .collect(),
    );
    frames.insert(
        2,
        (0..12)
            .map(|t| {
                let mut row = frame(2, t as f64);
                row.luma3 = Some([70.0, 70.0, 70.0]);
                row
            })
            .collect(),
    );
    frames.insert(
        3,
        (0..12)
            .map(|t| {
                let mut row = visible_work(t as f64);
                row.cam = Some(3);
                row.luma3 = Some([70.0, 70.0, 70.0]);
                row
            })
            .collect(),
    );
    let speech = [(Seconds::from_integer(0), Seconds::from_integer(2))];
    let spans = apply_backstops(
        vec![span(0, 8, 1)],
        &frames,
        &cams(),
        &PerCam::new(),
        1,
        [2, 3],
        &speech,
    );
    assert_eq!(
        spans,
        vec![span(0, 2, 1), span(2, 8, 3)],
        "activity beats brightness and picks visible work, not the steady empty camera: {spans:?}"
    );
}

#[test]
fn a_silence_gap_of_exactly_one_and_a_half_seconds_splits_to_work() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [
        (Seconds::from_integer(0), Seconds::from_integer(2)),
        (Seconds::new(7, 2), Seconds::from_integer(8)),
    ];
    let spans = speaker_activity(vec![span(0, 8, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![
            span(0, 2, 1),
            (Seconds::from_integer(2), Seconds::new(7, 2), 2),
            (Seconds::new(7, 2), Seconds::from_integer(8), 1),
        ],
        "the documented 1.5 s gap splits: {spans:?}"
    );
}

#[test]
fn a_short_speech_fragment_near_a_turn_does_not_extend_it() {
    let mut frames = FrameSet::new();
    frames.insert(
        1,
        (0..12)
            .map(|t| mouth_frame(1, t as f64, Some(14.0), None))
            .collect(),
    );
    frames.insert(2, (0..12).map(|t| visible_work(t as f64)).collect());
    let speech = [
        (Seconds::from_integer(0), Seconds::from_integer(2)),
        (Seconds::new(22, 10), Seconds::new(24, 10)),
    ];
    let spans = speaker_activity(vec![span(0, 8, 1)], &frames, &cams(), 1, [2, 3], &speech);
    assert_eq!(
        spans,
        vec![span(0, 2, 1), span(2, 8, 2)],
        "a 0.2 s fragment near the turn is ignored, not merged into speech: {spans:?}"
    );
}
