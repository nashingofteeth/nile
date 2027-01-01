use super::*;
use crate::Document;
use crate::timeline::NestedSequence;

fn nested_fixture() -> (Project, u32, u32) {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(Seconds::from_integer(30)), video)
        .unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(3),
    ))];
    p.select_sequence(1).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Sequence(NestedSequence::new(
            2,
            child,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
    ];
    (p, 1, child)
}

#[test]
fn nested_segment_validates_and_round_trips_in_parent_id_space() {
    let (p, _, child) = nested_fixture();
    p.validate().expect("valid nested project");
    assert_eq!(
        p.next_clip_id().unwrap(),
        3,
        "nested id joins parent segment ids"
    );
    let json = serde_json::to_string(&p).expect("serialize");
    let back: Project = serde_json::from_str(&json).expect("deserialize");
    assert_eq!(p, back);
    assert!(json.contains("\"Sequence\""), "{json}");
    assert!(json.contains(&format!("\"sequence\":{child}")), "{json}");
    p.invariants().expect("invariants accept nested");
}

#[test]
fn nested_validation_refuses_self_missing_cycle_bad_window_and_duplicate_id() {
    let (base, _, child) = nested_fixture();
    let mutate_nested = |change: &dyn Fn(&mut NestedSequence)| {
        let mut p = base.clone();
        let track = p.timeline.video_track_mut().unwrap();
        let Segment::Sequence(n) = &mut track.segments[1] else {
            panic!("nested")
        };
        change(n);
        p
    };

    let self_ref = mutate_nested(&|n| n.sequence = 1);
    assert!(matches!(
        self_ref.validate(),
        Err(ProjectError::NestedSelf(1, 2))
    ));

    let missing = mutate_nested(&|n| n.sequence = 99);
    assert!(matches!(
        missing.validate(),
        Err(ProjectError::NestedTarget(1, 2, 99))
    ));

    let too_long = mutate_nested(&|n| n.sequence_out = Seconds::from_integer(4));
    assert!(matches!(
        too_long.validate(),
        Err(ProjectError::NestedWindow(1, 2, _))
    ));

    let negative = mutate_nested(&|n| n.sequence_in = Seconds::from_integer(-1));
    let err = negative.validate().unwrap_err().to_string();
    assert!(err.contains("negative"), "{err}");

    let empty = mutate_nested(&|n| n.sequence_out = n.sequence_in);
    let err = empty.validate().unwrap_err().to_string();
    assert!(err.contains("non-positive window"), "{err}");

    let duplicate = mutate_nested(&|n| n.id = 1);
    assert!(matches!(
        duplicate.validate(),
        Err(ProjectError::SegmentDuplicate(1, 1))
    ));

    // Two sequences referencing each other form a cycle even when both
    // windows fit inside the other's one-second timeline.
    let mut cycle = Project::new();
    cycle.fps = Some(Seconds::from_integer(30));
    let second = cycle.add_sequence("Second", cycle.fps, None).unwrap();
    let s = Seconds::from_integer(1);
    cycle.timeline.video_track_mut().unwrap().segments = vec![Segment::Sequence(
        NestedSequence::new(1, second, Seconds::from_integer(0), s),
    )];
    cycle
        .sequence_mut(second)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        1,
        Seconds::from_integer(0),
        s,
    ))];
    assert!(matches!(
        cycle.validate(),
        Err(ProjectError::NestedCycle(..))
    ));
    let _ = child;
}

#[test]
fn clamp_clamps_nested_windows_children_first() {
    let (mut p, _, child) = nested_fixture();
    let leaf = p.add_sequence("Leaf", p.fps, p.video.clone()).unwrap();
    let asset = p.media[0].id;
    p.sequence_mut(leaf)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ))];
    // child now nests leaf with an overlong window, and parent nests child
    // with a window past child's current length.
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Sequence(NestedSequence::new(
        2,
        leaf,
        Seconds::from_integer(0),
        Seconds::from_integer(5),
    ))];
    let notes = edit::clamp_project_all(&mut p);
    assert!(!notes.is_empty(), "clamp reports repairs");
    let child_nested = match &p.sequence(child).unwrap().timeline.tracks[0].segments[0] {
        Segment::Sequence(n) => n.clone(),
        other => panic!("expected child nested, got {other:?}"),
    };
    assert_eq!(child_nested.sequence_out, Seconds::from_integer(2));
    let parent_nested = match &p.sequence(1).unwrap().timeline.tracks[0].segments[1] {
        Segment::Sequence(n) => n.clone(),
        other => panic!("expected parent nested, got {other:?}"),
    };
    assert_eq!(parent_nested.sequence_out, Seconds::from_integer(2));
    p.validate().expect("clamped project validates");
}

#[test]
fn clamp_drops_empty_nested_windows_and_folds_gaps() {
    let (mut p, _, child) = nested_fixture();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Sequence(NestedSequence::new(
            2,
            child,
            Seconds::from_integer(3),
            Seconds::from_integer(4),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
    ];
    let notes = edit::clamp_project_all(&mut p);
    assert!(notes.iter().any(|n| n.contains("dropped")), "{notes:?}");
    let segs = &p.timeline.video_track().unwrap().segments;
    assert_eq!(segs.len(), 1, "empty nested dropped; gaps folded: {segs:?}");
    assert_eq!(segs[0].duration(), Seconds::from_integer(2));
    p.validate().expect("clamped project validates");
}

#[test]
fn removing_a_sequence_referenced_by_nested_is_refused() {
    let (p, _, child) = nested_fixture();
    let mut doc = Document::new(p);
    let err = doc.remove_sequence(child).unwrap_err();
    assert!(
        matches!(err, ProjectError::SequenceInUse(id, ref used) if id == child && used == &vec![2]),
        "{err}"
    );
}

#[test]
fn clamp_all_snaps_after_child_end_clamp_and_is_save_stable() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    let video = p.video.clone();
    let child = p
        .add_sequence("Child", Some(Seconds::new(24, 1)), video)
        .unwrap();
    p.sequence_mut(child)
        .unwrap()
        .timeline
        .video_track_mut()
        .unwrap()
        .segments = vec![Segment::Clip(Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::new(1, 8),
    ))];
    p.select_sequence(1).unwrap();
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        child,
        Seconds::from_integer(0),
        Seconds::new(1, 7),
    ))];
    let revision = p.revision;
    let notes = edit::clamp_project_all(&mut p);
    assert!(!notes.is_empty(), "clamp reports the child-end snap repair");
    let nested = match &p.timeline.video_track().unwrap().segments[0] {
        Segment::Sequence(n) => n.clone(),
        other => panic!("expected nested, got {other:?}"),
    };
    assert_eq!(
        nested.sequence_out,
        Seconds::new(1, 10),
        "child end 1/8 snaps back onto the parent 30 fps grid after clamping"
    );
    p.validate().expect("clamped project validates");

    let first = p.clone();
    let second_notes = edit::clamp_project_all(&mut p);
    assert!(second_notes.is_empty(), "{second_notes:?}");
    assert_eq!(p, first, "a second save/clamp changes nothing");
    assert_eq!(p.revision, revision, "clamping does not bump revision");
}
