use super::*;
use std::path::Path;

#[test]
fn segments_flatten_clips_and_gaps_in_order() {
    let p = project_with_gap();
    let segs = segments(&p, 0, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![
            Segment::Clip {
                path: "/media/red.mp4".into(),
                start: Seconds::from_integer(1),
                length: Seconds::from_integer(2),
            },
            Segment::Gap {
                length: Seconds::from_integer(3)
            },
            Segment::Clip {
                path: "/media/red.mp4".into(),
                start: Seconds::from_integer(0),
                length: Seconds::from_integer(3),
            },
        ]
    );
}
#[test]
fn shorter_track_previews_its_tail_as_a_gap() {
    let mut p = project_with_gap(); // track 0 ends at 8 s
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![seg_clip(9, 0, 2)]; // 2 s
    let segs = segments(&p, ti, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![
            Segment::Clip {
                path: "/media/red.mp4".into(),
                start: Seconds::from_integer(0),
                length: Seconds::from_integer(2),
            },
            // Padded to the 8 s timeline so playback doesn't stop at 2 s.
            Segment::Gap {
                length: Seconds::from_integer(6)
            },
        ]
    );
}
#[test]
fn empty_track_previews_the_whole_timeline_as_black() {
    let mut p = project_with_gap(); // timeline ends at 8 s
    let ti = p.timeline.add_track(nle_core::timeline::TrackKind::Video);
    let segs = segments(&p, ti, Path::new("t.json")).unwrap();
    assert_eq!(
        segs,
        vec![Segment::Gap {
            length: Seconds::from_integer(8)
        }]
    );
}
#[test]
fn quote_always_uses_length_prefix() {
    assert_eq!(edl_quote("plain.mp4"), "%9%plain.mp4");
    assert_eq!(edl_quote("a,b;c"), "%5%a,b;c");
}
#[test]
fn assemble_uses_length_not_end() {
    let segs = vec![
        Segment::Clip {
            path: "/a.mp4".into(),
            start: Seconds::from_integer(1),
            length: Seconds::from_integer(2),
        },
        Segment::Gap {
            length: Seconds::new(3, 2),
        },
    ];
    let edl = assemble_edl(&segs, Some(Path::new("/cache/black.mp4"))).unwrap();
    // third field is LENGTH: red src [1..3), then 1.5s of black
    assert_eq!(edl, "%6%/a.mp4,1,2;%16%/cache/black.mp4,0,1.5");
}
#[test]
fn gap_without_black_file_is_an_error() {
    let segs = vec![Segment::Gap {
        length: Seconds::from_integer(1),
    }];
    assert!(matches!(
        assemble_edl(&segs, None),
        Err(PreviewError::NoSize)
    ));
}
#[test]
fn long_gaps_split_into_black_file_chunks() {
    let segs = vec![Segment::Gap {
        length: Seconds::from_integer(25),
    }];
    let edl = assemble_edl(&segs, Some(Path::new("/cache/black.mp4"))).unwrap();
    assert_eq!(
        edl,
        "%16%/cache/black.mp4,0,10;%16%/cache/black.mp4,0,10;%16%/cache/black.mp4,0,5"
    );
    // exactly one black file long stays a single entry
    let segs = vec![Segment::Gap {
        length: Seconds::from_integer(BLACK_FILE_SECS),
    }];
    let edl = assemble_edl(&segs, Some(Path::new("/cache/black.mp4"))).unwrap();
    assert_eq!(edl, "%16%/cache/black.mp4,0,10");
}
#[test]
fn edl_starts_with_prefix() {
    let p = project_with_gap();
    let segs = segments(&p, 0, Path::new("t.json")).unwrap();
    let edl = assemble_edl(&segs, Some(Path::new("/b.mp4"))).unwrap();
    assert!(edl.starts_with("%14%/media/red.mp4,1,2;"), "{edl}");
}
