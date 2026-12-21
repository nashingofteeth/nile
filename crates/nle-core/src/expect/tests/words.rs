use super::*;

#[test]
fn words_complete_passes_when_audio_covers_the_range() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::WordsComplete {
                min_coverage: 1.0,
                transcript: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap()
            .contains("not that words are present"),
        "the limitation must be stated"
    );
}

#[test]
fn words_complete_fails_a_silent_picture_and_accepts_partial_coverage() {
    // #3 has no audio stream and there is no audio track: 0% coverage.
    let silent = project_with(vec![track(vec![clip(1, 3, 10)])]);
    let report = report(&[(150, shot(1, 3))]);
    let outcome = evaluate(
        &silent,
        &report,
        &range(
            Expectation::WordsComplete {
                min_coverage: 0.5,
                transcript: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Fail);

    // A three-second audio bed over a five-second shot is 60%.
    let partial = project_with(vec![
        track(vec![clip(1, 3, 10)]),
        audio_track(vec![clip(2, 1, 3), Segment::Gap(Gap { duration: s(2) })]),
    ]);
    let at_edge = evaluate(
        &partial,
        &report,
        &range(
            Expectation::WordsComplete {
                min_coverage: 0.6,
                transcript: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(at_edge.result, CheckResult::Pass, "{at_edge:?}");
    let too_much = evaluate(
        &partial,
        &report,
        &range(
            Expectation::WordsComplete {
                min_coverage: 0.7,
                transcript: None,
            },
            0,
            5,
        ),
    );
    assert_eq!(too_much.result, CheckResult::Fail);
}

#[test]
fn words_complete_counts_transition_audio() {
    // The transition is the only audible material: the clip the anchor
    // resolves through sits on a second track with a silent asset.
    let anchored = |transition: Segment| {
        project_with(vec![track(vec![transition]), track(vec![clip(1, 3, 5)])])
    };
    let report = report(&[(150, shot(1, 3))]);
    // Clip → clip: both sides carry audio, so the dissolve sounds.
    let pair = anchored(dissolve(1, Some(2), 5));
    let outcome = evaluate(&pair, &report, &range(words(1.0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Clip → black: the acrossfade still takes the clip side's audio.
    let fade = anchored(dissolve(1, None, 5));
    let outcome = evaluate(&fade, &report, &range(words(1.0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");

    // Both sides silent: black is silence and asset #3 has no audio.
    let silent = anchored(dissolve(3, Some(3), 5));
    let outcome = evaluate(&silent, &report, &range(words(1.0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Fail);
}

#[test]
fn audio_is_judged_per_asset_not_per_track() {
    // A video-only asset on an audio track is silent, exactly as the
    // exporter's per-input `has_audio` sees it.
    let silent = project_with(vec![
        track(vec![clip(1, 3, 10)]),
        audio_track(vec![clip(2, 3, 5)]),
    ]);
    let report = report(&[(150, shot(1, 3))]);
    let outcome = evaluate(&silent, &report, &range(words(1.0), 0, 5));
    assert_eq!(
        outcome.result,
        CheckResult::Fail,
        "an audio-track clip with a silent asset"
    );

    // A video clip's own audio counts even with no audio track.
    let sound = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let outcome = evaluate(&sound, &report, &range(words(1.0), 0, 5));
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
}

#[test]
fn a_transcript_payload_is_unverifiable() {
    let project = project_with(vec![track(vec![clip(1, 1, 10)])]);
    let report = report(&[(150, shot(1, 1))]);
    let outcome = evaluate(
        &project,
        &report,
        &range(
            Expectation::WordsComplete {
                min_coverage: 1.0,
                transcript: Some("t1-0000000000000000".into()),
            },
            0,
            5,
        ),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable);
    assert!(outcome.detail.unwrap().contains("not found"));
}

#[test]
fn a_stored_word_inside_one_clip_passes() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("hello", 1, 2)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.detail.as_deref(), Some("1/1 words complete"));
}

#[test]
fn a_word_cut_by_a_trim_is_incomplete() {
    // The clip starts at source 2, so the word's first second is gone.
    let project = project_with(vec![track(vec![spanned_clip(1, 2, 12, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("hello", 1, 3)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        // source 2..7 is timeline 0..5
        &range(with_transcript(&hash, 1.0), 2, 7),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("0/1 words complete"), "{detail}");
    assert!(
        detail.contains("\"hello\" at source 1 s is cut"),
        "{detail}"
    );
}

#[test]
fn a_word_cut_by_either_span_edge_is_incomplete() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(
            1,
            vec![word("early", 1, 3), word("late", 6, 8)],
        ))
        .unwrap();
    // The anchor is timeline 2..7: both words straddle an edge.
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 2, 7),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("0/2 words complete"), "{detail}");
    assert!(
        detail.contains("\"early\" at source 1 s is cut"),
        "{detail}"
    );
}

#[test]
fn a_transcript_words_check_refuses_a_point_anchor() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("hello", 1, 2)]))
        .unwrap();
    // A point has no interval a whole word could occupy; a vacuous pass
    // would claim more than the check can prove.
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 2, 2),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    let detail = outcome.detail.unwrap_or_default();
    assert!(detail.contains("timeline range"), "{detail}");
}

#[test]
fn a_speed_change_maps_words_through_the_rate() {
    // A 2x clip reads source 0..10 over timeline 0..5, so the anchor's
    // source 4..8 is timeline 2..4.
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 2)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("inside", 4, 6)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 4, 8),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    // "no words" would also pass; the count proves the word mapped in.
    assert_eq!(outcome.detail.as_deref(), Some("1/1 words complete"));

    // The same rate makes source 3..6 time out to timeline 1.5..3, which
    // starts before the anchor at 2.
    let hash = store
        .import(&transcript(
            1,
            vec![word("straddle", 3, 6), word("inside", 4, 6)],
        ))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 4, 8),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap()
            .contains("1/2 words complete; \"straddle\" at source 3 s is cut")
    );
}

#[test]
fn a_word_span_end_maps_through_the_shown_rate() {
    // The 2× clip starts 4 s into the timeline, so source 0..10 is
    // timeline 4..9 and a `Shown`'s end is `tl_start + span / speed`.
    // This does not fail on the pre-fix arithmetic, which computes the
    // same 9: it guards a future refactor that drops `tl_start` and keeps
    // only the span, putting the end at 5 s — before the anchor — and
    // wrongly refusing it.
    let project = project_with(vec![track(vec![
        Segment::Gap(Gap { duration: s(4) }),
        spanned_clip(1, 0, 10, 2),
    ])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("tail", 8, 10)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        // Clip-relative source 8..10 is timeline 8..9.
        &range(with_transcript(&hash, 1.0), 8, 10),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.detail.as_deref(), Some("1/1 words complete"));
}

#[test]
fn a_split_inside_a_word_is_incomplete() {
    let project = project_with(vec![track(vec![
        spanned_clip(1, 0, 5, 1),
        Segment::Clip(Clip::new(2, 1, s(5), s(10))),
    ])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("split", 4, 6)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap()
            .contains("0/1 words complete; \"split\" at source 4 s is cut")
    );
}

#[test]
fn a_word_outside_the_span_is_a_vacuous_pass() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("later", 8, 9)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(
        outcome.detail.as_deref(),
        Some("no transcript words in the anchored span")
    );
}

#[test]
fn a_transcript_asset_outside_the_anchor_is_unverifiable() {
    // Asset #1 is on the sequence at timeline 10..15; the anchor is on
    // clip #2 at 0..5, where the transcript cannot describe the picture.
    let project = project_with(vec![track(vec![
        clip(2, 2, 5),
        Segment::Gap(Gap { duration: s(5) }),
        clip(1, 1, 5),
    ])]);
    let report = report(&[(150, shot(2, 2)), (150, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("hello", 1, 2)]))
        .unwrap();
    let annotation = expectation(with_transcript(&hash, 1.0), 2, s(0), s(5));
    let outcome = evaluate_with(
        &project,
        &report,
        &annotation,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    let detail = outcome.detail.unwrap_or_default();
    assert!(detail.contains("not in the anchored span"), "{detail}");
}

#[test]
fn partial_word_coverage_honours_min_coverage() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("whole", 1, 2), word("cut", 4, 7)]))
        .unwrap();
    let annotation = range(with_transcript(&hash, 0.5), 0, 5);
    let outcome = evaluate_with(
        &project,
        &report,
        &annotation,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.detail.as_deref(), Some("1/2 words complete"));

    let strict = range(with_transcript(&hash, 0.75), 0, 5);
    let outcome = evaluate_with(
        &project,
        &report,
        &strict,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Fail, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("1/2 words complete"));
}

#[test]
fn a_missing_or_misspelled_transcript_is_unverifiable() {
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();

    let missing = range(with_transcript("t1-0000000000000000", 1.0), 0, 5);
    let outcome = evaluate_with(
        &project,
        &report,
        &missing,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    let detail = outcome.detail.unwrap();
    assert!(detail.contains("not found"), "{detail}");
    assert!(detail.contains("t1-0000000000000000"), "{detail}");

    let misspelled = range(with_transcript("../take", 1.0), 0, 5);
    let outcome = evaluate_with(
        &project,
        &report,
        &misspelled,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("not a transcript hash"));
}

#[test]
fn a_transcript_asset_must_exist_sound_and_be_shown() {
    let report = report(&[(300, shot(1, 1))]);
    let (_dir, store) = temp_store();

    // The transcript names an asset the project does not have.
    let project = project_with(vec![track(vec![spanned_clip(1, 0, 10, 1)])]);
    let hash = store
        .import(&transcript(9, vec![word("ghost", 1, 2)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("not in the project"));

    // Asset #3 probes without an audio stream.
    let silent = project_with(vec![track(vec![Segment::Clip(Clip::new(
        1,
        3,
        s(0),
        s(10),
    ))])]);
    let hash = store
        .import(&transcript(3, vec![word("mute", 1, 2)]))
        .unwrap();
    let outcome = evaluate_with(
        &silent,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(outcome.detail.unwrap().contains("has no audio"));

    // Asset #4 exists with audio but is on nobody's track here.
    let hash = store
        .import(&transcript(4, vec![word("away", 1, 2)]))
        .unwrap();
    let outcome = evaluate_with(
        &project,
        &report,
        &range(with_transcript(&hash, 1.0), 0, 5),
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap()
            .contains("not on the checked sequence")
    );
}

#[test]
fn hostile_transition_side_does_not_panic() {
    // A hand-edited side with large coprime rationals makes `span / dur`
    // overflow the exact rational; the words check skips it instead of
    // panicking in `Ratio`.
    let big = 10_000_000_000_000_000i64;
    let hostile = Segment::Transition(Transition {
        id: 1,
        dur: Seconds::new(1, big - 1),
        kind: TransitionKind::Dissolve,
        a: TransitionSource::Clip {
            asset: 1,
            src_in: Seconds::new(1, big),
            src_out: Seconds::new(big - 1, big),
            effects: Vec::new(),
            owner: None,
        },
        b: TransitionSource::Black,
    });
    let project = project_with(vec![track(vec![hostile]), track(vec![clip(1, 3, 5)])]);
    let report = report(&[(150, shot(1, 3))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("blend", 1, 2)]))
        .unwrap();
    let expect = range(with_transcript(&hash, 1.0), 0, 5);
    let outcome = evaluate_with(
        &project,
        &report,
        &expect,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap_or_default()
            .contains("not on the checked sequence")
    );
}

#[test]
fn a_transition_side_shows_words_and_a_muted_track_does_not() {
    let report = report(&[(150, shot(1, 3))]);
    let (_dir, store) = temp_store();
    let hash = store
        .import(&transcript(1, vec![word("blend", 1, 2)]))
        .unwrap();
    let expect = range(with_transcript(&hash, 1.0), 0, 5);

    // Track 1's dissolve side is asset #1's material; the anchor resolves
    // on the silent clip below it.
    let crossfade = project_with(vec![
        track(vec![clip(1, 3, 5)]),
        track(vec![dissolve(1, Some(2), 5)]),
    ]);
    let outcome = evaluate_with(
        &crossfade,
        &report,
        &expect,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Pass, "{outcome:?}");
    assert_eq!(outcome.detail.as_deref(), Some("1/1 words complete"));

    // The same clip on a muted track is not in the mix.
    let mut muted = track(vec![Segment::Clip(Clip::new(2, 1, s(0), s(5)))]);
    muted.muted = true;
    let hidden = project_with(vec![track(vec![clip(1, 3, 5)]), muted]);
    let outcome = evaluate_with(
        &hidden,
        &report,
        &expect,
        &AnalysisStores::with_transcripts(store.clone()),
    );
    assert_eq!(outcome.result, CheckResult::Unverifiable, "{outcome:?}");
    assert!(
        outcome
            .detail
            .unwrap()
            .contains("not on the checked sequence")
    );
}
