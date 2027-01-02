use super::*;

#[test]
fn settings_mismatch_is_refused_per_field_and_matches_flatten() {
    let (mut p, asset) = base_project();
    let build = |p: &mut Project, mutate: &dyn Fn(&mut crate::project::Sequence)| {
        let c = new_child(p, "Check");
        set_sequence_tracks(p, c, vec![video_track(vec![clip(1, asset, 0, 2)])]);
        mutate(p.sequence_mut(c).expect("sequence"));
        set_root_tracks(p, vec![video_track(vec![nested(2, c, 0, 2)])]);
    };

    let check = |mutate: &dyn Fn(&mut crate::project::Sequence), field: &'static str| {
        let mut project = p.clone();
        build(&mut project, mutate);
        let target = project.sequences.last().expect("child").id;
        assert_eq!(
            flatten_sequence(&project, 1, None).unwrap_err(),
            FlattenError::SettingsMismatch {
                sequence: target,
                field,
            }
        );
    };

    check(&|s| s.fps = Some(secs(24)), "fps");
    check(
        &|s| {
            s.video = Some(VideoSettings {
                width: 640,
                height: 360,
            })
        },
        "video",
    );
    check(&|s| s.fit = Fit::Contain, "fit");
    check(&|s| s.audio.normalize = true, "audio");
    check(&|s| s.audio_source = AudioSource::Tracks, "audio_source");
    check(&|s| s.export_preset = ExportPreset::Max, "export_preset");

    let default_child = new_child(&mut p, "Same");
    set_sequence_tracks(
        &mut p,
        default_child,
        vec![video_track(vec![clip(1, asset, 0, 2)])],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![nested(2, default_child, 0, 2)])],
    );
    flatten_sequence(&p, 1, None).expect("matching defaults flatten");

    // Transitive mismatch: root matches middle, middle differs from leaf.
    let middle = new_child(&mut p, "Middle");
    let leaf = new_child(&mut p, "Leaf");
    p.sequence_mut(leaf).unwrap().fps = Some(secs(24));
    set_sequence_tracks(&mut p, leaf, vec![video_track(vec![clip(1, asset, 0, 2)])]);
    set_sequence_tracks(
        &mut p,
        middle,
        vec![video_track(vec![nested(1, leaf, 0, 2)])],
    );
    set_root_tracks(&mut p, vec![video_track(vec![nested(1, middle, 0, 2)])]);
    assert_eq!(
        flatten_sequence(&p, 1, None).unwrap_err(),
        FlattenError::SettingsMismatch {
            sequence: leaf,
            field: "fps",
        }
    );
}

#[test]
fn windowed_leaves_keep_speed_text_and_adjustment_semantics() {
    let (mut p, asset) = base_project();
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            speed_clip(1, asset, 2, 8, secs(2)),
            Segment::Text(TextSegment {
                id: 2,
                duration: secs(2),
                text: "title".to_string(),
                style: TextStyle::default(),
            }),
            Segment::Adjustment(AdjustmentSegment {
                id: 3,
                duration: secs(2),
                effects: Vec::new(),
            }),
        ])],
    );

    let flat = flatten_sequence(&p, 1, Some((secs(1), secs(6)))).expect("flatten");
    assert_flat(&flat);
    let track = &flat.timeline.tracks[0];
    assert_eq!(segment_durations(track), vec![secs(2), secs(2), secs(1)]);
    // 2x clip timeline [0,3) sliced [1,3): source advances 2 per timeline sec.
    assert_eq!(clip_source(&track.segments[0]), (secs(4), secs(8)));
    match &track.segments[0] {
        Segment::Clip(c) => assert_eq!(c.speed, secs(2)),
        _ => unreachable!(),
    }
    let clip_id = match &track.segments[0] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    let text_id = match &track.segments[1] {
        Segment::Text(t) => t.id,
        _ => unreachable!(),
    };
    let adjustment_id = match &track.segments[2] {
        Segment::Adjustment(a) => a.id,
        _ => unreachable!(),
    };
    assert_eq!(
        flat.origins[&clip_id],
        SegmentOrigin {
            sequence: 1,
            segment: 1,

            nested: Vec::new(),
        }
    );
    assert_eq!(
        flat.origins[&text_id],
        SegmentOrigin {
            sequence: 1,
            segment: 2,

            nested: Vec::new(),
        }
    );
    assert_eq!(
        flat.origins[&adjustment_id],
        SegmentOrigin {
            sequence: 1,
            segment: 3,

            nested: Vec::new(),
        }
    );
}

#[test]
fn aligned_window_including_transition_keeps_typed_or_valid_policy() {
    let (mut p, asset) = base_project();
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            clip(1, asset, 0, 2),
            transition(2, asset),
            clip(3, asset, 2, 4),
        ])],
    );
    p.invariants()
        .expect("complete transition fixture is valid");

    let err = flatten_sequence(&p, 1, Some((secs(0), secs(3)))).unwrap_err();
    let detail = match err {
        FlattenError::TransitionAdjacency {
            sequence: 1,
            detail,
        } => detail,
        other => panic!("expected typed transition refusal, got {other:?}"),
    };
    assert!(
        detail.starts_with("track 0: transition side b has no matching clip"),
        "{detail}"
    );
    assert!(!detail.contains(": :"), "single colon expected: {detail}");

    let err = flatten_sequence(&p, 1, Some((secs(2), secs(5)))).unwrap_err();
    assert!(
        matches!(
            err,
            FlattenError::TransitionAdjacency {
                sequence: 1,
                ref detail,
            } if detail.starts_with("track 0: transition side a has no matching clip")
        ),
        "{err:?}"
    );

    let flat = flatten_sequence(&p, 1, Some((secs(0), secs(5))))
        .expect("complete transition with both neighbours flattens");
    assert_flat(&flat);
    flat_project_invariants(&p, &flat).expect("flattened complete transition passes invariants");
}

#[test]
fn root_tracks_map_original_track_numbers_to_flattened_base_tracks() {
    let (mut p, asset) = base_project();
    let child = new_child(&mut p, "Child");
    set_sequence_tracks(
        &mut p,
        child,
        vec![
            video_track(vec![clip(1, asset, 0, 2)]),
            audio_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    set_root_tracks(
        &mut p,
        vec![
            video_track(vec![nested(1, child, 0, 2)]),
            audio_track(vec![clip(2, asset, 0, 2)]),
        ],
    );
    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_eq!(
        flat.timeline.tracks.len(),
        3,
        "child audio extra follows base"
    );
    assert_eq!(
        flat.root_tracks,
        vec![0, 2],
        "root video maps to child-video; root audio maps past the child-audio extra"
    );

    // A flat sequence maps every root track to itself.
    let (mut flat_project, asset) = base_project();
    set_root_tracks(
        &mut flat_project,
        vec![
            video_track(vec![clip(1, asset, 0, 1)]),
            audio_track(vec![clip(2, asset, 0, 1)]),
        ],
    );
    let flat = flatten_sequence(&flat_project, 1, None).expect("flat");
    assert_eq!(flat.root_tracks, vec![0, 1]);
}
