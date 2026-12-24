use super::*;
use crate::analysis::{
    AnalyzerInfo, PRODUCT_VERSION, ProductSample, SAMPLE_VERSION, SourceSignature,
};
use crate::testing::Probe;
use crate::timeline::{Clip, Gap, Segment, Track, TrackKind};

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn project() -> Project {
    let mut p = Project::new();
    p.fps = Some(s(30));
    p.add_asset("/media/a.mp4".into(), Probe::new().duration("10").build())
        .unwrap();
    p.timeline.tracks = vec![Track {
        kind: TrackKind::Video,
        muted: false,
        sync: true,
        segments: vec![
            Segment::Clip(Clip::new(1, 1, s(0), s(2))),
            Segment::Clip(Clip::new(2, 1, s(0), s(1))),
            Segment::Gap(Gap { duration: s(1) }),
            Segment::Clip(Clip::new(3, 1, s(0), s(2))),
        ],
    }];
    p
}

fn word(text: &str, start: i64, end: i64) -> Word {
    Word {
        text: text.into(),
        start: s(start),
        end: s(end),
    }
}

fn audio_product(windows: Vec<AudioWindowLevel>, start: Seconds) -> AnalysisProduct {
    AnalysisProduct {
        version: PRODUCT_VERSION,
        analyzer: AnalyzerInfo {
            name: "audio-levels".into(),
            version: 1,
        },
        sample: ProductSample {
            version: SAMPLE_VERSION,
            key: "0000000000000000".into(),
            params: "0000000000000000".into(),
            source: SourceSignature {
                source: "/media/a.mp4".into(),
                source_arg: "/media/a.mp4".into(),
                source_size: 1,
                source_mtime_secs: 1,
                source_mtime_nanos: 0,
            },
        },
        result: ProductResult::AudioLevels {
            start,
            sample_rate: 10,
            channels: 1,
            window_samples: 10,
            windows,
        },
    }
}

#[test]
fn sheet_cells_resolve_times_and_cut_points_exactly() {
    let p = project();
    let cells = sheet_cells(
        &p,
        Some(1),
        &[Seconds::new(3, 2), Seconds::new(1, 2)],
        false,
    )
    .expect("cells");
    assert_eq!(cells.len(), 2);
    assert_eq!(cells[0].frame, 15);
    assert_eq!(cells[0].time, Seconds::new(1, 2));
    assert_eq!(cells[0].label, "0.5s");
    assert_eq!(cells[1].frame, 45);
    assert_eq!(cells[1].label, "1.5s");

    let cuts = sheet_cells(&p, None, &[], true).expect("cuts");
    let frames: Vec<i64> = cuts.iter().map(|cell| cell.frame).collect();
    assert_eq!(frames, vec![0, 60, 120], "clip starts, gap start skipped");

    let duplicate = sheet_cells(&p, None, &[s(1), Seconds::new(101, 100)], false).unwrap();
    assert_eq!(duplicate.len(), 1, "same frame deduplicated");
}

#[test]
fn sheet_cells_refuse_empty_out_of_range_and_over_cap_inputs() {
    let p = project();
    assert!(sheet_cells(&p, Some(99), &[s(1)], false).is_err());
    assert!(sheet_cells(&p, None, &[], false).is_err());
    assert!(sheet_cells(&p, None, &[s(6)], false).is_err());
    assert!(sheet_cells(&p, None, &[s(1); MAX_SHEET_CELLS + 1], false).is_err());
    let mut no_fps = p.clone();
    no_fps.fps = None;
    assert!(sheet_cells(&no_fps, None, &[s(1)], false).is_err());
}

#[test]
fn transcript_slice_keeps_words_silence_and_bounds() {
    let transcript = Transcript::new(
        1,
        vec![
            word("hello", 0, 1),
            word("world", 1, 2),
            word("again", 5, 6),
            word("end", 9, 10),
        ],
    );
    let hash = transcript.hash();
    let slice = slice_transcript(
        &transcript,
        &hash,
        s(0),
        s(7),
        Seconds::new(1, 2),
        MAX_TRANSCRIPT_WORDS,
    )
    .expect("slice");
    assert_eq!(slice.words.len(), 3);
    assert_eq!(slice.total_words, 3);
    assert!(!slice.truncated);
    assert_eq!(
        slice.silences,
        vec![
            SilenceGap {
                start: s(2),
                end: s(5),
                duration: s(3),
            },
            SilenceGap {
                start: s(6),
                end: s(7),
                duration: s(1),
            },
        ]
    );

    let tiny = slice_transcript(&transcript, &hash, s(0), s(7), s(1), 1).expect("tiny");
    assert_eq!(tiny.words.len(), 1);
    assert_eq!(tiny.total_words, 3);
    assert!(tiny.truncated);

    let empty = slice_transcript(&transcript, &hash, s(2), s(5), s(1), 20).expect("empty");
    assert!(empty.words.is_empty());
    assert_eq!(
        empty.silences,
        vec![SilenceGap {
            start: s(2),
            end: s(5),
            duration: s(3),
        }]
    );
}

#[test]
fn transcript_slice_refuses_bad_windows_and_caps() {
    let transcript = Transcript::new(1, vec![word("hello", 0, 1)]);
    let hash = transcript.hash();
    assert!(slice_transcript(&transcript, &hash, s(-1), s(1), s(1), 10).is_err());
    assert!(slice_transcript(&transcript, &hash, s(2), s(1), s(1), 10).is_err());
    assert!(
        slice_transcript(&transcript, &hash, s(0), s(MAX_SLICE_SECONDS + 1), s(1), 10).is_err()
    );
    assert!(slice_transcript(&transcript, &hash, s(0), s(1), s(0), 10).is_err());
    assert!(slice_transcript(&transcript, &hash, s(0), s(1), s(1), 0).is_err());
    assert!(
        slice_transcript(
            &transcript,
            &hash,
            s(0),
            s(1),
            s(1),
            MAX_TRANSCRIPT_WORDS + 1
        )
        .is_err()
    );
}

fn window(index: u64, rms: u32, peak: u32) -> AudioWindowLevel {
    AudioWindowLevel {
        start: index * 10,
        samples: 10,
        rms_millionths: rms,
        peak_millionths: peak,
    }
}

#[test]
fn level_slice_maps_source_times_and_summarizes() {
    let product = audio_product(
        vec![
            window(0, 100, 500),
            window(1, 200, 300),
            window(2, 0, 0),
            window(3, 300, 700),
        ],
        s(0),
    );
    let hash = product.hash();
    let slice = slice_levels(&hash, &product, None, None, 10).expect("slice");
    assert_eq!(slice.windows.len(), 4);
    assert_eq!(slice.windows[0].start, s(0));
    assert_eq!(slice.windows[3].end, s(4));
    assert_eq!(slice.summary.min_rms_millionths, Some(0));
    assert_eq!(slice.summary.max_rms_millionths, Some(300));
    assert_eq!(slice.summary.min_peak_millionths, Some(0));
    assert_eq!(slice.summary.max_peak_millionths, Some(700));
    assert_eq!(slice.summary.silent_windows, 1);
    assert!(!slice.truncated);

    let windowed = slice_levels(&hash, &product, Some(s(1)), Some(s(2)), 10).unwrap();
    assert_eq!(windowed.windows.len(), 2);
    assert_eq!(windowed.windows[0].start, s(1));
    assert_eq!(windowed.windows[1].end, s(3));

    let capped = slice_levels(&hash, &product, None, None, 2).unwrap();
    assert_eq!(capped.windows.len(), 2);
    assert_eq!(capped.total_windows, 4);
    assert!(capped.truncated);
}

#[test]
fn level_slice_refuses_bad_products_windows_and_caps() {
    let product = audio_product(vec![window(0, 100, 500)], s(0));
    let hash = product.hash();
    assert!(slice_levels("bad", &product, None, None, 10).is_err());
    assert!(slice_levels(&hash, &product, Some(s(1)), None, 10).is_err());
    assert!(slice_levels(&hash, &product, None, None, 0).is_err());
    assert!(slice_levels(&hash, &product, None, None, MAX_LEVEL_WINDOWS + 1).is_err());
    let mut wrong = product.clone();
    wrong.result = ProductResult::MeanLuma {
        luma_milli: vec![1],
    };
    assert!(slice_levels(&hash, &wrong, None, None, 10).is_err());
}

#[test]
fn level_slice_refuses_invalid_product() {
    let product = audio_product(
        vec![
            window(0, 100, 500),
            AudioWindowLevel {
                start: 100,
                samples: 10,
                rms_millionths: 200,
                peak_millionths: 300,
            },
        ],
        s(0),
    );
    assert!(product.validate().is_err(), "fixture is non-contiguous");
    let hash = product.hash();
    let error = slice_levels(&hash, &product, None, None, 10).unwrap_err();
    assert!(error.contains("product is invalid"), "{error}");
}
