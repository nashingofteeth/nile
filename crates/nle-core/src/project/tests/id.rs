use super::*;

#[test]
fn add_asset_refuses_at_the_reserved_max_and_leaves_the_pool_unchanged() {
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.media.push(Asset {
        id: last,
        path: "/media/a.mp4".into(),
        probe: probe_report("10", 320, 240, "30/1", false),
    });
    let before = p.clone();
    // Both calls refuse: the next id would be the reserved `u32::MAX`.
    for path in ["/media/b.mp4", "/media/c.mp4"] {
        assert!(matches!(
            p.add_asset(path.into(), probe_report("10", 320, 240, "30/1", false)),
            Err(ProjectError::IdExhausted("asset", id)) if id == last
        ));
    }
    assert_eq!(p, before, "the pool and its ids are unchanged");
}

#[test]
fn clip_ids_are_fresh_across_inserts() {
    let p = sample_project();
    let ids: Vec<u32> = p
        .timeline
        .video_track()
        .unwrap()
        .segments
        .iter()
        .filter_map(|s| match s {
            Segment::Clip(c) => Some(c.id),
            Segment::Gap(_)
            | Segment::Transition(_)
            | Segment::Text(_)
            | Segment::Adjustment(_)
            | Segment::Sequence(_) => None,
        })
        .collect();
    assert_eq!(ids, vec![1, 2]);
}

#[test]
fn validate_refuses_every_id_at_the_u32_ceiling() {
    // A hand-edited id at the ceiling would make the next allocator do
    // `u32::MAX + 1`: a debug panic and a release wrap to 0. Validation
    // refuses it before a loaded project can reach that allocator.
    let ceiling = u32::MAX;

    let mut p = sample_project();
    p.sequences[0].id = ceiling;
    p.active = ceiling;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("sequence", u32::MAX))
    ));

    let mut p = sample_project();
    p.media[0].id = ceiling;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("asset", u32::MAX))
    ));

    let mut p = sample_project();
    p.add_group(
        "CAM 3",
        vec![MediaPart {
            asset: 1,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(2),
        }],
    )
    .unwrap();
    p.groups[0].id = ceiling;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("group", u32::MAX))
    ));

    let mut p = sample_project();
    p.add_annotation(
        1,
        AnnotationKind::Marker { text: None },
        Anchor::Source {
            source: SourceRef::Asset { id: 1 },
            time: Seconds::from_integer(0),
        },
        provenance(),
    )
    .unwrap();
    p.annotations[0].id = ceiling;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("annotation", u32::MAX))
    ));

    let mut p = sample_project();
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = ceiling;
    }
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));

    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let batch = edit::add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut history = History::default();
    history.apply(&mut p, batch, 0).unwrap();
    let transition = p
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .iter_mut()
        .find_map(|segment| match segment {
            Segment::Transition(transition) => Some(transition),
            _ => None,
        })
        .expect("the added transition");
    transition.id = ceiling;
    assert!(matches!(
        p.validate(),
        Err(ProjectError::IdExhausted("clip", u32::MAX))
    ));
}

#[test]
fn the_last_ordinary_id_validates_and_allocation_stops_before_the_reserved_max() {
    // `u32::MAX` is reserved; `u32::MAX - 1` is the last id an allocator
    // may hand out. A family one below it still allocates that id, then
    // refuses once it is in use.
    let last = u32::MAX - 1;
    let below = u32::MAX - 2;

    let mut p = sample_project();
    p.sequences[0].id = below;
    p.active = below;
    assert!(p.validate().is_ok());
    assert_eq!(p.next_sequence_id().unwrap(), last);
    p.sequences[0].id = last;
    p.active = last;
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_sequence_id(),
        Err(ProjectError::IdExhausted("sequence", id)) if id == last
    ));

    let mut p = Project::new();
    p.add_asset(
        "/media/a.mp4".into(),
        probe_report("10", 320, 240, "30/1", false),
    )
    .expect("asset");
    p.media[0].id = below;
    assert!(p.validate().is_ok());
    assert_eq!(p.next_asset_id().unwrap(), last);
    p.media[0].id = last;
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_asset_id(),
        Err(ProjectError::IdExhausted("asset", id)) if id == last
    ));

    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.add_group(
        "CAM 3",
        vec![MediaPart {
            asset,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(2),
        }],
    )
    .expect("group");
    p.groups[0].id = below;
    assert!(p.validate().is_ok());
    assert_eq!(p.next_group_id().unwrap(), last);
    p.groups[0].id = last;
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_group_id(),
        Err(ProjectError::IdExhausted("group", id)) if id == last
    ));

    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.add_annotation(
        1,
        AnnotationKind::Marker { text: None },
        Anchor::Source {
            source: SourceRef::Asset { id: asset },
            time: Seconds::from_integer(0),
        },
        provenance(),
    )
    .expect("annotation");
    p.annotations[0].id = below;
    assert!(p.validate().is_ok());
    assert_eq!(p.next_annotation_id().unwrap(), last);
    p.annotations[0].id = last;
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_annotation_id(),
        Err(ProjectError::IdExhausted("annotation", id)) if id == last
    ));

    let mut p = sample_project();
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = below;
    }
    assert!(p.validate().is_ok());
    assert_eq!(p.next_clip_id().unwrap(), last);
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = last;
    }
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_clip_id(),
        Err(ProjectError::IdExhausted("clip", id)) if id == last
    ));

    // Transitions share the clip id space: a transition at the last
    // ordinary id must still be seen by the allocator.
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let batch = edit::add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut history = History::default();
    history.apply(&mut p, batch, 0).unwrap();
    fn set_transition_id(project: &mut Project, id: u32) {
        let transition = project
            .timeline
            .video_track_mut()
            .unwrap()
            .segments
            .iter_mut()
            .find_map(|segment| match segment {
                Segment::Transition(transition) => Some(transition),
                _ => None,
            })
            .expect("the added transition");
        transition.id = id;
    }
    set_transition_id(&mut p, below);
    assert!(p.validate().is_ok());
    assert_eq!(p.next_clip_id().unwrap(), last);
    set_transition_id(&mut p, last);
    assert!(p.validate().is_ok());
    assert!(matches!(
        p.next_clip_id(),
        Err(ProjectError::IdExhausted("clip", id)) if id == last
    ));
}

#[test]
fn exhausted_allocators_refuse_before_changing_the_project() {
    // `u32::MAX` is reserved, so the last legal id refuses the next
    // allocation. No path may push first and fail later.
    let last = u32::MAX - 1;
    let mut p = Project::new();
    p.sequences[0].id = last;
    p.active = last;
    let before = p.clone();
    assert!(matches!(
        p.add_sequence("Next", None, None),
        Err(ProjectError::IdExhausted("sequence", id)) if id == last
    ));
    assert_eq!(p, before, "no sequence was pushed");

    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    let parts = || {
        vec![MediaPart {
            asset,
            group_start: Seconds::from_integer(0),
            file_start: Seconds::from_integer(0),
            duration: Seconds::from_integer(2),
        }]
    };
    p.add_group("CAM 3", parts()).unwrap();
    p.groups[0].id = last;
    let before = p.clone();
    assert!(matches!(
        p.add_group("CAM 4", parts()),
        Err(ProjectError::IdExhausted("group", id)) if id == last
    ));
    assert_eq!(p, before, "no group was pushed");

    let mut p = Project::new();
    let (asset, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("10", 320, 240, "30/1", false),
        )
        .expect("asset");
    let marker = || AnnotationKind::Marker { text: None };
    let anchor = || Anchor::Source {
        source: SourceRef::Asset { id: asset },
        time: Seconds::from_integer(0),
    };
    p.add_annotation(1, marker(), anchor(), provenance())
        .unwrap();
    p.annotations[0].id = last;
    let before = p.clone();
    assert!(matches!(
        p.add_annotation(1, marker(), anchor(), provenance()),
        Err(ProjectError::IdExhausted("annotation", id)) if id == last
    ));
    assert_eq!(p, before, "no annotation was pushed");

    let mut p = Project::new();
    p.add_asset(
        "/media/a.mp4".into(),
        probe_report("10", 320, 240, "30/1", false),
    )
    .expect("asset");
    p.media[0].id = last;
    let before = p.clone();
    assert!(matches!(
        p.next_asset_id(),
        Err(ProjectError::IdExhausted("asset", id)) if id == last
    ));
    assert_eq!(p, before, "the asset allocator is read-only");

    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = last;
    }
    let before = p.clone();
    assert!(matches!(
        p.next_clip_id(),
        Err(ProjectError::IdExhausted("clip", id)) if id == last
    ));
    assert!(
        matches!(
            edit::split_on(&p, 0, 1.0),
            Err(EditError::Project(ProjectError::IdExhausted("clip", id))) if id == last
        ),
        "{:?}",
        edit::split_on(&p, 0, 1.0)
    );
    assert_eq!(p, before, "the split planner mutated nothing");
}

#[test]
fn a_derive_refuses_an_exhausted_annotation_id_before_adding_a_sequence() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.add_annotation(
        1,
        AnnotationKind::Expectation {
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        },
        Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        provenance(),
    )
    .unwrap();
    p.annotations[0].id = u32::MAX - 1;
    let before = p.clone();
    assert!(matches!(
        p.derive_sequence(1, "Copy", None, None),
        Err(ProjectError::IdExhausted("annotation", id)) if id == u32::MAX - 1
    ));
    assert_eq!(
        p, before,
        "the copy and its expectation ids are prepared before any push"
    );
}

#[test]
fn a_regeneration_refuses_an_exhausted_annotation_id_before_mutating() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    p.add_annotation(
        1,
        AnnotationKind::Expectation {
            expect: Expectation::Cam {
                asset: Some(1),
                group: None,
                tolerance_frames: 0,
            },
        },
        Anchor::Timeline {
            start: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(0),
            },
            end: ClipPoint {
                clip: 1,
                source: Seconds::from_integer(1),
            },
        },
        provenance(),
    )
    .unwrap();
    let copy = p.derive_sequence(1, "Copy", None, None).unwrap();
    p.annotations[0].id = u32::MAX - 1;
    p.annotations[1].id = u32::MAX - 2;
    let before = p.clone();
    assert!(matches!(
        p.regenerate_sequence(copy, false),
        Err(ProjectError::IdExhausted("annotation", id)) if id == u32::MAX - 1
    ));
    assert_eq!(
        p, before,
        "the refreshed expectation ids are allocated before any mutation"
    );
}

#[test]
fn a_derive_refuses_a_second_expectation_before_adding_a_sequence() {
    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let expectation = || {
        (
            AnnotationKind::Expectation {
                expect: Expectation::Cam {
                    asset: Some(1),
                    group: None,
                    tolerance_frames: 0,
                },
            },
            Anchor::Timeline {
                start: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(0),
                },
                end: ClipPoint {
                    clip: 1,
                    source: Seconds::from_integer(1),
                },
            },
        )
    };
    for _ in 0..2 {
        let (kind, anchor) = expectation();
        p.add_annotation(1, kind, anchor, provenance()).unwrap();
    }
    p.annotations[0].id = u32::MAX - 3;
    p.annotations[1].id = u32::MAX - 2;
    let before = p.clone();
    assert!(matches!(
        p.derive_sequence(1, "Copy", None, None),
        Err(ProjectError::IdExhausted("annotation", id)) if id == u32::MAX - 1
    ));
    assert_eq!(
        p.sequences.len(),
        before.sequences.len(),
        "no copy was pushed"
    );
    assert_eq!(p, before, "the first copied id was not retained");
    assert!(p.validate().is_ok(), "the source project is still valid");
}

#[test]
fn segment_id_refuses_zero_and_the_reserved_ceiling() {
    assert_eq!(SegmentId::new(0), Err(SegmentIdError::Zero));
    assert_eq!(SegmentId::new(u32::MAX), Err(SegmentIdError::Reserved));
    assert_eq!(SegmentId::new(1).unwrap().get(), 1);
    assert_eq!(SegmentId::new(u32::MAX - 1).unwrap().get(), u32::MAX - 1);
}

#[test]
fn validate_rejects_zero_ids_for_stored_segments() {
    let mut p = sample_project();
    if let Segment::Clip(clip) = &mut p.timeline.video_track_mut().unwrap().segments[0] {
        clip.id = 0;
    }
    assert!(matches!(p.validate(), Err(ProjectError::IdZero("clip"))));

    let mut p = sample_project();
    p.fps = Some(Seconds::from_integer(30));
    let batch = edit::add_transition_on(
        &p,
        0,
        2.0,
        TransitionKind::Dissolve,
        Seconds::from_integer(1),
    )
    .unwrap();
    let mut history = History::default();
    history.apply(&mut p, batch, 0).unwrap();
    if let Some(Segment::Transition(tr)) = p
        .timeline
        .video_track_mut()
        .unwrap()
        .segments
        .iter_mut()
        .find(|s| matches!(s, Segment::Transition(_)))
    {
        tr.id = 0;
    }
    assert!(matches!(p.validate(), Err(ProjectError::IdZero("clip"))));

    let mut p = sample_project();
    p.timeline
        .video_track_mut()
        .unwrap()
        .segments
        .push(Segment::Text(crate::timeline::TextSegment {
            id: 0,
            duration: Seconds::from_integer(1),
            text: "title".into(),
            style: Default::default(),
        }));
    assert!(matches!(p.validate(), Err(ProjectError::IdZero("clip"))));
}
