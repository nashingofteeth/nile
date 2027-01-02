use super::*;

#[test]
fn recursive_nesting_uses_leaf_provenance_and_allows_repeated_siblings() {
    let (mut p, asset) = base_project();
    let middle = new_child(&mut p, "Middle");
    let leaf = new_child(&mut p, "Leaf");
    set_sequence_tracks(&mut p, leaf, vec![video_track(vec![clip(5, asset, 0, 2)])]);
    set_sequence_tracks(
        &mut p,
        middle,
        vec![video_track(vec![nested(9, leaf, 0, 2)])],
    );
    set_root_tracks(
        &mut p,
        vec![video_track(vec![
            nested(2, middle, 0, 2),
            nested(3, middle, 0, 2),
        ])],
    );

    let flat = flatten_sequence(&p, 1, None).expect("flatten");
    assert_flat(&flat);
    let track = &flat.timeline.tracks[0];
    assert_eq!(segment_durations(track), vec![secs(2), secs(2)]);
    let first = match &track.segments[0] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    let second = match &track.segments[1] {
        Segment::Clip(c) => c.id,
        _ => unreachable!(),
    };
    assert_ne!(first, second);
    for (id, root_segment) in [(first, 2), (second, 3)] {
        assert_eq!(
            flat.origins[&id],
            SegmentOrigin {
                sequence: leaf,
                segment: 5,
                nested: vec![
                    NestedStep {
                        segment: root_segment,
                        sequence: middle,
                        sequence_in: secs(0),
                        sequence_out: secs(2),
                    },
                    NestedStep {
                        segment: 9,
                        sequence: leaf,
                        sequence_in: secs(0),
                        sequence_out: secs(2),
                    },
                ],
            },
            "each root nested segment keeps its own chain identity"
        );
    }
    assert_eq!(flat.origins.len(), 2);
}
