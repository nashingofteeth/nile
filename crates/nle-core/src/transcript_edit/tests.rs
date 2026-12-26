use super::*;
use crate::analysis::Word;
use crate::time::format_seconds;
use crate::timeline::{Clip, Gap, Segment, Timeline, Track, TrackKind};

fn s(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn half(n: i64) -> Seconds {
    Seconds::new(n, 2)
}

fn word(text: &str, start: Seconds, end: Seconds) -> Word {
    Word {
        text: text.to_string(),
        start,
        end,
    }
}

fn transcript(words: Vec<Word>) -> Transcript {
    Transcript::new(1, words)
}

fn clip(id: u32, asset_in: Seconds, asset_out: Seconds, speed: Seconds) -> Segment {
    let mut clip = Clip::new(id, 1, asset_in, asset_out);
    clip.speed = speed;
    Segment::Clip(clip)
}

fn gap(duration: Seconds) -> Segment {
    Segment::Gap(Gap { duration })
}

fn project(segments: Vec<Segment>) -> Project {
    let mut p = Project::new();
    p.fps = Some(s(30));
    p.timeline = Timeline {
        tracks: vec![Track {
            kind: TrackKind::Video,
            muted: false,
            sync: true,
            segments,
        }],
    };
    p
}

#[test]
fn selection_maps_through_trim_speed_and_track_offset() {
    // Timeline: gap 2s, then a 2x clip reading source 10..20 (5 s timeline).
    let p = project(vec![gap(s(2)), clip(1, s(10), s(20), s(2))]);
    let t = transcript(vec![
        word("a", s(10), s(11)),
        word("b", s(12), s(13)),
        word("c", s(15), s(16)),
        word("d", s(19), s(20)),
    ]);
    let mapped = map_transcript_selection(&p, 0, &t, WordSelection::new(1, 2).unwrap()).unwrap();
    assert_eq!(
        mapped,
        vec![MappedRange {
            track: 0,
            start: s(3),
            end: s(5),
        }],
        "source 12..16 at speed 2 after a 2s gap is timeline 3..5"
    );
    let all = map_transcript_selection(&p, 0, &t, WordSelection::new(0, 3).unwrap()).unwrap();
    assert_eq!(
        all[0],
        MappedRange {
            track: 0,
            start: s(2),
            end: s(7),
        }
    );
}

#[test]
fn split_clips_merge_into_one_contiguous_range() {
    // Source 0..2 maps to timeline 1..3, source 2..4 to timeline 3..5.
    let p = project(vec![
        gap(s(1)),
        clip(1, s(0), s(2), s(1)),
        clip(2, s(2), s(4), s(1)),
    ]);
    let t = transcript(vec![word("a", s(1), s(2)), word("b", s(2), s(3))]);
    let mapped = map_transcript_selection(&p, 0, &t, WordSelection::word(0)).unwrap();
    assert_eq!(
        mapped,
        vec![MappedRange {
            track: 0,
            start: s(2),
            end: s(3),
        }]
    );
    assert_eq!(mapped.len(), 1, "adjacent mapped pieces merge");
}

#[test]
fn a_hole_in_the_track_yields_two_ranges() {
    let p = project(vec![
        clip(1, s(0), s(5), s(1)),
        gap(s(1)),
        clip(2, s(10), s(15), s(1)),
    ]);
    let t = transcript(vec![word("a", s(4), s(11))]);
    let mapped = map_transcript_selection(&p, 0, &t, WordSelection::word(0)).unwrap();
    assert_eq!(
        mapped,
        vec![
            MappedRange {
                track: 0,
                start: s(4),
                end: s(5),
            },
            MappedRange {
                track: 0,
                start: s(6),
                end: s(7),
            },
        ]
    );
}

#[test]
fn a_selection_outside_the_placed_clips_is_refused() {
    let p = project(vec![clip(1, s(0), s(5), s(1))]);
    let t = transcript(vec![word("gone", s(50), s(51))]);
    let error = map_transcript_selection(&p, 0, &t, WordSelection::word(0)).unwrap_err();
    assert_eq!(
        error,
        TranscriptEditError::NoTimelineRange { track: 0, asset: 1 }
    );
    assert!(format!("{error}").contains("track 0"));
}

#[test]
fn cut_plans_replace_range_actions_from_the_end() {
    // Two separate placements of asset 1; a selection of both words maps to
    // two ranges. The actions must run the later range first.
    let p = project(vec![
        clip(1, s(0), s(1), s(1)),
        gap(s(1)),
        clip(2, s(0), s(1), s(1)),
    ]);
    let t = transcript(vec![word("one", s(0), s(1))]);
    let plan =
        plan_transcript_edit(&p, 0, &t, WordSelection::word(0), TranscriptEditMode::Cut).unwrap();
    assert_eq!(plan.removed.len(), 2);
    assert_eq!(plan.selected, plan.removed);
    assert_eq!(plan.focus, s(0));
    assert_eq!(plan.actions.len(), 2);
    assert!(matches!(
        &plan.actions[0],
        Action::ReplaceRange {
            track: 0,
            start,
            end,
            segments
        } if (*start - 2.0).abs() < 1e-12 && (*end - 3.0).abs() < 1e-12 && segments.is_empty()
    ));
    assert!(matches!(
        &plan.actions[1],
        Action::ReplaceRange {
            track: 0,
            start,
            end,
            segments
        } if (*start - 0.0).abs() < 1e-12 && (*end - 1.0).abs() < 1e-12 && segments.is_empty()
    ));
}

#[test]
fn keep_cuts_the_unselected_prefix_and_suffix() {
    let p = project(vec![clip(1, s(0), s(4), s(1))]);
    let t = transcript(vec![
        word("one", s(0), s(1)),
        word("two", s(1), s(2)),
        word("three", s(2), s(3)),
        word("four", s(3), s(4)),
    ]);
    let selection = WordSelection::new(1, 2).unwrap();
    let plan = plan_transcript_edit(&p, 0, &t, selection, TranscriptEditMode::Keep).unwrap();
    assert_eq!(
        plan.selected,
        vec![MappedRange {
            track: 0,
            start: s(1),
            end: s(3),
        }]
    );
    assert_eq!(
        plan.removed,
        vec![
            MappedRange {
                track: 0,
                start: s(0),
                end: s(1),
            },
            MappedRange {
                track: 0,
                start: s(3),
                end: s(4),
            },
        ]
    );
    assert_eq!(plan.actions.len(), 2);
    assert_eq!(
        plan.focus,
        s(0),
        "the removed 0..1 prefix compacts the kept start from 1 to 0"
    );
}

#[test]
fn keeping_every_word_needs_no_actions() {
    let p = project(vec![clip(1, s(0), s(2), s(1))]);
    let t = transcript(vec![word("one", s(0), s(1)), word("two", s(1), s(2))]);
    let plan = plan_transcript_edit(
        &p,
        0,
        &t,
        WordSelection::new(0, 1).unwrap(),
        TranscriptEditMode::Keep,
    )
    .unwrap();
    assert!(plan.removed.is_empty());
    assert!(plan.actions.is_empty());
}

#[test]
fn keep_ignores_unselected_words_outside_the_timeline() {
    // Only the middle word is on the timeline; keeping it is a no-op rather
    // than a refusal for the missing prefix/suffix.
    let p = project(vec![clip(1, s(1), s(2), s(1))]);
    let t = transcript(vec![
        word("gone", s(0), s(1)),
        word("here", s(1), s(2)),
        word("gone", s(2), s(3)),
    ]);
    let plan =
        plan_transcript_edit(&p, 0, &t, WordSelection::word(1), TranscriptEditMode::Keep).unwrap();
    assert!(plan.removed.is_empty());
    assert!(plan.actions.is_empty());
}

#[test]
fn keep_last_word_lands_on_the_compacted_start() {
    let p = project(vec![clip(1, s(0), s(4), s(1))]);
    let t = transcript(vec![
        word("one", s(0), s(1)),
        word("two", s(1), s(2)),
        word("three", s(2), s(3)),
        word("four", s(3), s(4)),
    ]);
    let plan =
        plan_transcript_edit(&p, 0, &t, WordSelection::word(3), TranscriptEditMode::Keep).unwrap();
    assert_eq!(plan.selected[0].start, s(3));
    assert_eq!(plan.removed[0].start, s(0));
    assert_eq!(plan.removed[0].end, s(3));
    assert_eq!(plan.focus, s(0), "removing the 3 s prefix lands at 0");
}

#[test]
fn keep_focus_accounts_for_removed_prefix_on_a_repeated_placement() {
    let p = project(vec![
        clip(1, s(0), s(2), s(1)),
        gap(s(1)),
        clip(2, s(0), s(2), s(1)),
    ]);
    let t = transcript(vec![word("one", s(0), s(1)), word("two", s(1), s(2))]);
    let plan =
        plan_transcript_edit(&p, 0, &t, WordSelection::word(1), TranscriptEditMode::Keep).unwrap();
    assert_eq!(
        plan.selected
            .iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>(),
        vec![(s(1), s(2)), (s(4), s(5))]
    );
    assert_eq!(
        plan.removed
            .iter()
            .map(|range| (range.start, range.end))
            .collect::<Vec<_>>(),
        vec![(s(0), s(1)), (s(3), s(4))]
    );
    assert_eq!(
        plan.focus,
        s(0),
        "only the removed 0..1 range before the selected first placement moves focus"
    );
}

#[test]
fn invalid_selections_and_tracks_are_typed_refusals() {
    let p = project(vec![clip(1, s(0), s(1), s(1))]);
    let t = transcript(vec![word("one", s(0), s(1))]);
    assert!(matches!(
        WordSelection::new(2, 1),
        Err(TranscriptEditError::ReversedSelection { .. })
    ));
    assert_eq!(
        map_transcript_selection(&p, 0, &t, WordSelection::word(1)).unwrap_err(),
        TranscriptEditError::WordOutOfRange { index: 1, count: 1 }
    );
    assert_eq!(
        map_transcript_selection(
            &project(vec![]),
            0,
            &transcript(vec![]),
            WordSelection::word(0)
        )
        .unwrap_err(),
        TranscriptEditError::EmptyTranscript
    );
    assert_eq!(
        map_transcript_selection(&p, 3, &t, WordSelection::word(0)).unwrap_err(),
        TranscriptEditError::TrackNotFound { track: 3 }
    );
    assert_eq!(
        TranscriptEditError::NoTimelineRange { track: 0, asset: 1 }.user_message(),
        "selected words map to no timeline range on track 1 for asset #1"
    );
    assert_eq!(
        TranscriptEditError::WordOutOfRange { index: 4, count: 4 }.user_message(),
        "word 5 is out of range for a transcript with 4 word(s)"
    );
    assert_eq!(
        TranscriptEditError::ReversedSelection { first: 1, last: 0 }.user_message(),
        "word selection starts at 2 after it ends at 1"
    );
}

#[test]
fn times_are_exact_rationals_not_float_round_trips() {
    let p = project(vec![clip(1, half(1), Seconds::new(3, 2), s(1))]);
    let t = transcript(vec![word("w", half(1), Seconds::new(3, 2))]);
    let mapped = map_transcript_selection(&p, 0, &t, WordSelection::word(0)).unwrap();
    assert_eq!(mapped[0].start, s(0));
    assert_eq!(mapped[0].end, s(1));
    assert_eq!(format_seconds(&mapped[0].end), "1");
}
