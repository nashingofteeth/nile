//! Linked non-ripple gap-edge trims resolve one snapped edge per member gap.

use super::*;
use crate::timeline::Gap;

fn gap(dur: i64) -> Segment {
    Segment::Gap(Gap {
        duration: Seconds::from_integer(dur),
    })
}

fn linked_with_track1(track1: Vec<Segment>) -> Project {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(1, 0, 1), gap(3), clip(2, 2, 4)];
    p.timeline.tracks[1].segments = track1;
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![2, 4] },
        0.0,
    )
    .unwrap();
    p
}

fn compatible() -> Project {
    linked_with_track1(vec![
        Segment::Clip(Clip {
            id: 3,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(2),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        gap(2),
        Segment::Clip(Clip {
            id: 4,
            asset: 1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ])
}

fn clips(p: &Project, track: usize) -> Vec<Clip> {
    p.timeline.tracks[track]
        .segments
        .iter()
        .filter_map(|seg| match seg {
            Segment::Clip(c) => Some(c.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn linked_gap_trim_out_allows_compatible_different_gap_lengths() {
    let mut p = compatible();
    let before = p.clone();
    let mut h = History::default();
    let mut reg = None;
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimOut {
            track: 0,
            at: 3.0,
            ripple: false,
            target: None,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    for track in 0..2 {
        let a = clips(&p, track).last().cloned().expect("linked clip");
        assert_eq!(a.asset_in, Seconds::from_integer(1), "track {track}");
        assert_eq!(a.asset_out, Seconds::from_integer(4), "track {track}");
    }
    let gap_dur = |p: &Project, track: usize| {
        p.timeline.tracks[track]
            .segments
            .iter()
            .find_map(|seg| match seg {
                Segment::Gap(g) => Some(g.duration),
                _ => None,
            })
            .unwrap()
    };
    assert_eq!(gap_dur(&p, 0), Seconds::from_integer(2));
    assert_eq!(gap_dur(&p, 1), Seconds::from_integer(1));
    // Both linked clips now start at the same snapped timeline edge.
    let start = |p: &Project, track: usize| {
        let tr = &p.timeline.tracks[track];
        let ci = tr.clip_index(if track == 0 { 2 } else { 4 }).unwrap();
        tr.start_of(ci)
    };
    assert_eq!(start(&p, 0), start(&p, 1));
    assert_eq!(start(&p, 0), Seconds::from_integer(3));
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());

    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), 0);
}

#[test]
fn linked_gap_trim_in_allows_compatible_different_gap_lengths() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let asset = p
        .add_asset("/media/red.mp4".into(), probe_report("10"))
        .expect("asset")
        .0;
    p.timeline.add_track(TrackKind::Video);
    let clip = |id, start, end| {
        Segment::Clip(Clip {
            id,
            asset,
            asset_in: Seconds::from_integer(start),
            asset_out: Seconds::from_integer(end),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        })
    };
    p.timeline.tracks[0].segments = vec![clip(2, 2, 4), gap(3)];
    p.timeline.tracks[1].segments = vec![clip(4, 2, 4), gap(2)];
    let mut h = History::default();
    let mut reg = None;
    run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::Link { clips: vec![2, 4] },
        0.0,
    )
    .unwrap();
    let before = p.clone();
    let mut h = History::default();
    let out = run_action(
        &mut p,
        &mut h,
        &mut reg,
        &Action::TrimIn {
            track: 0,
            at: 3.0,
            ripple: false,
            target: None,
        },
        0.0,
    )
    .unwrap();
    assert!(out.changed, "{out:?}");
    for track in 0..2 {
        let a = &clips(&p, track)[0];
        assert_eq!(a.asset_out, Seconds::from_integer(5), "track {track}");
        assert_eq!(
            p.timeline.tracks[track].segments.last().unwrap().duration(),
            if track == 0 {
                Seconds::from_integer(2)
            } else {
                Seconds::from_integer(1)
            }
        );
    }
    assert!(p.invariants().is_ok(), "{:?}", p.invariants());
    run_action(&mut p, &mut h, &mut reg, &Action::Undo, 0.0).unwrap();
    assert_eq!(p.timeline.tracks, before.timeline.tracks);
    assert_eq!(h.depth(), 0);
}

#[test]
fn linked_gap_trim_refuses_mismatched_or_missing_gap_layouts() {
    let mismatch = linked_with_track1(vec![
        Segment::Clip(Clip {
            id: 3,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(3),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        gap(1),
        Segment::Clip(Clip {
            id: 4,
            asset: 1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ]);
    let absent = linked_with_track1(vec![
        Segment::Clip(Clip {
            id: 3,
            asset: 1,
            asset_in: Seconds::from_integer(0),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
        Segment::Clip(Clip {
            id: 4,
            asset: 1,
            asset_in: Seconds::from_integer(2),
            asset_out: Seconds::from_integer(4),
            speed: Seconds::from_integer(1),
            effects: Vec::new(),
            link: None,
        }),
    ]);
    for (label, mut p) in [("mismatch", mismatch), ("absent", absent)] {
        let before = p.clone();
        let mut h = History::default();
        let mut reg = None;
        let err = run_action(
            &mut p,
            &mut h,
            &mut reg,
            &Action::TrimOut {
                track: 0,
                at: 2.0,
                ripple: false,
                target: None,
            },
            0.0,
        )
        .unwrap_err();
        assert!(matches!(err, EditError::LinkGroup(_, _)), "{label}: {err}");
        assert_eq!(p.timeline.tracks, before.timeline.tracks, "{label}");
        assert_eq!(h.depth(), 0, "{label}");
    }
}
