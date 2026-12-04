use super::*;

#[test]
fn digital_silence_is_dead() {
    assert_eq!(
        audio_verdict(
            Some(-90.3),
            Some(-90.3),
            0.0,
            Some(300.0),
            AudioThresholds::default()
        )
        .verdict,
        "dead"
    );
}

#[test]
fn peaks_at_full_scale_are_clipping_risk() {
    let verdict = audio_verdict(
        Some(-41.6),
        Some(0.0),
        0.0,
        Some(300.0),
        AudioThresholds::default(),
    );
    assert_eq!(verdict.verdict, "check");
    assert!(verdict.flags.join(" ").contains("clipping"));
}

#[test]
fn mostly_silent_tracks_are_dead_even_with_a_stray_peak() {
    assert_eq!(
        audio_verdict(
            Some(-70.0),
            Some(-3.0),
            950.0,
            Some(1000.0),
            AudioThresholds::default()
        )
        .verdict,
        "dead"
    );
}

#[test]
fn a_healthy_track_is_ok() {
    let verdict = audio_verdict(
        Some(-29.0),
        Some(-1.9),
        0.0,
        Some(4719.0),
        AudioThresholds::default(),
    );
    assert_eq!(verdict.verdict, "ok");
    assert!(verdict.flags.is_empty());
}

#[test]
fn clipped_seconds_group_across_small_gaps() {
    let events = group_clip_events(&[1.2, 2.9, 3.0, 8.0, 9.0], 2.0);
    assert_eq!(
        events,
        [
            ClipEvent {
                start: 1.0,
                end: 4.0,
                seconds: 3
            },
            ClipEvent {
                start: 8.0,
                end: 10.0,
                seconds: 2
            }
        ]
    );
}

#[test]
fn events_inside_takes_are_marked_and_summarized() {
    let events = group_clip_events(&[100.0, 101.0, 200.0], 2.0);
    let takes = [AudioTake {
        item: Some("skills.template".into()),
        title: Some("Template".into()),
        start: 95.0,
        end: 110.0,
    }];
    let in_takes = clip_events_in_takes(&events, &takes, 1.0);
    assert_eq!(in_takes.len(), 1);
    assert_eq!(in_takes[0].take.item.as_deref(), Some("skills.template"));
    let verdict = clip_verdict(&events, &in_takes);
    assert_eq!(verdict.verdict, "check");
    assert_eq!(verdict.seconds, 3);
    assert_eq!(verdict.events, 2);
    assert_eq!(verdict.in_takes, 1);
    assert!(verdict.note.contains("inside a lesson take"));
}

#[test]
fn clean_clipping_is_ok() {
    let events = group_clip_events(&[100.0], 2.0);
    let verdict = clip_verdict(&events, &[]);
    assert_eq!(verdict.verdict, "ok");
    assert!(verdict.note.contains("none inside a lesson take"));
}

#[test]
fn coverage_audio_keeps_the_event_arrays_and_the_in_take_count() {
    // clipgen's coverage block: `events` is the array (the verdict's count is
    // dropped), `inTakes` stays a count and `inTakeEvents` carries the take.
    let events = group_clip_events(&[100.0, 101.0, 200.0], 2.0);
    let takes = [AudioTake {
        item: Some("skills.template".into()),
        title: Some("Template".into()),
        start: 95.0,
        end: 110.0,
    }];
    let in_takes = clip_events_in_takes(&events, &takes, 1.0);
    let block = coverage_audio(&events, &in_takes);
    assert_eq!(block.verdict, "check");
    assert_eq!(block.seconds, 3);
    assert_eq!(block.in_takes, 1);
    assert_eq!(block.events, events);
    assert_eq!(block.in_take_events, in_takes);
    let json = serde_json::to_value(&block).unwrap();
    assert!(json["events"].is_array());
    assert_eq!(json["inTakes"], 1);
    assert_eq!(json["inTakeEvents"].as_array().unwrap().len(), 1);
}

fn burst_signal(n: usize, seed: u64) -> Vec<f64> {
    let mut state = seed;
    (0..n)
        .map(|index| {
            state = (state * 1_103_515_245 + 12_345) & 0x7fff_ffff;
            let noise = (state as f64 / 0x7fff_ffff as f64 - 0.5) * 0.2;
            let burst = if index % 400 < 120 {
                (index as f64 * 0.31).sin() + (index as f64 * 0.07).sin()
            } else {
                0.0
            };
            burst + noise
        })
        .collect()
}

#[test]
fn the_envelope_keeps_length_and_decays_a_pulse() {
    let mut samples = vec![0.0; 100];
    samples[50] = 8.0;
    let envelope = audio_envelope(&samples, 4);
    assert_eq!(envelope.len(), 100);
    assert!(envelope[50] > 0.0);
    assert!(envelope[53] > 0.0);
    assert_eq!(envelope[60], 0.0);
}

fn delayed(signal: &[f64], delay: usize) -> Vec<f64> {
    let mut out = vec![0.0; delay];
    out.extend_from_slice(&signal[..signal.len() - delay]);
    out
}

#[test]
fn best_lag_recovers_positive_and_negative_delays() {
    let signal = burst_signal(4000, 7);
    let a = audio_envelope(&signal, 5);
    let later = audio_envelope(&delayed(&signal, 7), 5);
    assert_eq!(best_audio_lag(&a, &later, 50, 0.2).lag, 7);
    let mut advanced = signal[5..].to_vec();
    advanced.extend(std::iter::repeat_n(0.0, 5));
    let earlier = audio_envelope(&advanced, 5);
    assert_eq!(best_audio_lag(&a, &earlier, 50, 0.2).lag, -5);
}

#[test]
fn a_short_signal_is_not_confident() {
    let lag = best_audio_lag(&[0.0; 20], &[0.0; 20], 10, 0.2);
    assert!(!lag.confident);
    assert_eq!(lag.corr, 0.0);
}

#[test]
fn an_infinite_duration_is_not_dead() {
    assert_ne!(
        audio_verdict(
            None,
            None,
            f64::INFINITY,
            Some(f64::INFINITY),
            AudioThresholds::default()
        )
        .verdict,
        "dead"
    );
}
