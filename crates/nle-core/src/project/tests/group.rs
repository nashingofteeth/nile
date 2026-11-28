use super::*;

#[test]
fn media_groups_round_trip_and_validate() {
    let mut p = sample_project();
    let id = p
        .add_group(
            "CAM 3",
            vec![
                MediaPart {
                    asset: 1,
                    group_start: Seconds::from_integer(0),
                    file_start: Seconds::from_integer(0),
                    duration: Seconds::from_integer(2),
                },
                MediaPart {
                    asset: 2,
                    group_start: Seconds::from_integer(3),
                    file_start: Seconds::from_integer(2),
                    duration: Seconds::from_integer(2),
                },
            ],
        )
        .unwrap();
    assert_eq!(id, 1);
    assert_eq!(
        p.group(id).unwrap().group_time(&Seconds::from_integer(1)),
        Some((1, Seconds::from_integer(1)))
    );
    let text = serde_json::to_string(&p).unwrap();
    let back: Project = serde_json::from_str(&text).unwrap();
    assert_eq!(back.groups, p.groups);
    assert!(p.validate().is_ok());

    let mut bad = p.clone();
    bad.groups[0].parts[0].file_start = Seconds::from_integer(i64::MAX);
    assert!(matches!(
        bad.validate(),
        Err(ProjectError::Group(1, ref msg)) if msg.contains("file time overflow")
    ));

    assert!(matches!(
        p.add_group(
            "bad",
            vec![MediaPart {
                asset: 99,
                group_start: Seconds::from_integer(0),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(1),
            }]
        ),
        Err(ProjectError::Group(_, ref msg)) if msg.contains("not pooled")
    ));

    let mut bad = p.clone();
    bad.groups[0].parts[0].duration = Seconds::from_integer(11);
    assert!(matches!(
        bad.validate(),
        Err(ProjectError::Group(1, ref msg)) if msg.contains("past")
    ));

    let mut bad = p.clone();
    bad.groups[0].parts[1].group_start = Seconds::from_integer(1);
    assert!(matches!(
        bad.validate(),
        Err(ProjectError::Group(1, ref msg)) if msg.contains("overlaps")
    ));

    let mut bad = p.clone();
    bad.groups[0].parts.push(MediaPart {
        asset: 1,
        group_start: Seconds::from_integer(6),
        file_start: Seconds::from_integer(1),
        duration: Seconds::from_integer(2),
    });
    assert!(matches!(
        bad.validate(),
        Err(ProjectError::Group(1, ref msg)) if msg.contains("overlap in asset")
    ));

    let mut bad = p.clone();
    bad.groups[0].parts[0].asset = 99;
    assert!(matches!(bad.validate(), Err(ProjectError::Group(1, _))));

    let mut bad = p.clone();
    bad.groups[0].parts.clear();
    assert!(matches!(bad.validate(), Err(ProjectError::Group(1, _))));

    let mut bad = p.clone();
    bad.groups.push(bad.groups[0].clone());
    assert!(matches!(bad.validate(), Err(ProjectError::Group(1, _))));
}

#[test]
fn group_time_map_composes_timeline_file_and_group_time() {
    use crate::timeline::{Clip, Gap, Segment};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("20", 320, 240, "30/1", false),
        )
        .expect("asset");
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            asset,
            asset,
            Seconds::from_integer(0),
            Seconds::from_integer(2),
        )),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        Segment::Clip(Clip::new(
            2,
            asset,
            Seconds::from_integer(10),
            Seconds::from_integer(12),
        )),
    ];
    let group = p
        .add_group(
            "CAM 3",
            vec![
                MediaPart {
                    asset,
                    group_start: Seconds::from_integer(0),
                    file_start: Seconds::from_integer(0),
                    duration: Seconds::from_integer(2),
                },
                MediaPart {
                    asset,
                    group_start: Seconds::from_integer(3),
                    file_start: Seconds::from_integer(10),
                    duration: Seconds::from_integer(2),
                },
            ],
        )
        .unwrap();
    let map = p.group_time_map(1, 0, group, asset).unwrap();
    assert_eq!(
        map.map(&Seconds::from_integer(1)),
        Some(Seconds::from_integer(1))
    );
    assert_eq!(map.map(&Seconds::from_integer(2)), None, "timeline gap");
    assert_eq!(map.map(&Seconds::new(7, 2)), Some(Seconds::new(7, 2)));
    assert_eq!(map.inverse(&Seconds::new(7, 2)), Some(Seconds::new(7, 2)));
    assert_eq!(map.inverse(&Seconds::new(5, 2)), None, "group gap");
    let second = p
        .add_group(
            "CAM 3 copy",
            vec![MediaPart {
                asset,
                group_start: Seconds::from_integer(10),
                file_start: Seconds::from_integer(0),
                duration: Seconds::from_integer(2),
            }],
        )
        .unwrap();
    let map2 = p.group_time_map(1, 0, second, asset).unwrap();
    assert_eq!(
        map2.map(&Seconds::from_integer(0)),
        Some(Seconds::from_integer(10))
    );
    assert!(p.group_time_map(1, 0, group, 99).unwrap().is_empty());
    assert!(matches!(
        p.group_time_map(1, 0, 99, asset),
        Err(ProjectError::GroupNotFound(99))
    ));
    assert!(matches!(
        p.group_time_map(1, 99, group, asset),
        Err(ProjectError::TrackNotFound(99))
    ));
    assert!(matches!(
        p.group_time_map(99, 0, group, asset),
        Err(ProjectError::SequenceNotFound(99))
    ));
}

#[test]
fn group_parts_follow_argument_order() {
    let mut p = Project::new();
    let (a, _) = p
        .add_asset(
            "/media/a.mp4".into(),
            probe_report("2", 320, 240, "30/1", false),
        )
        .expect("asset");
    let (b, _) = p
        .add_asset(
            "/media/b.mp4".into(),
            probe_report("3", 320, 240, "30/1", false),
        )
        .expect("asset");
    let parts = p
        .group_parts(&["/media/b.mp4".into(), "/media/a.mp4".into()])
        .unwrap();

    assert_eq!(parts[0].asset, b);
    assert_eq!(parts[0].group_start, Seconds::from_integer(0));
    assert_eq!(parts[1].asset, a);
    assert_eq!(parts[1].group_start, Seconds::from_integer(3));
    assert!(
        parts
            .iter()
            .all(|part| part.file_start == Seconds::from_integer(0))
    );
}

#[test]
fn group_parts_refuse_duplicates_missing_and_unknown_durations() {
    let mut p = Project::new();
    p.add_asset(
        "/media/a.mp4".into(),
        probe_report("2", 320, 240, "30/1", false),
    )
    .expect("asset");
    let mut nodur = probe_report("2", 320, 240, "30/1", false);
    nodur.format.duration = None;
    p.add_asset("/media/b.webm".into(), nodur).expect("asset");

    assert!(matches!(
        p.group_parts(&["/media/a.mp4".into(), "/media/a.mp4".into()]),
        Err(ProjectError::Group(_, ref detail)) if detail.contains("listed twice")
    ));
    assert!(matches!(
        p.group_parts(&["/media/a.mp4".into(), "/media/nope.mp4".into()]),
        Err(ProjectError::Group(_, ref detail)) if detail.contains("not pooled")
    ));
    assert!(matches!(
        p.group_parts(&["/media/a.mp4".into(), "/media/b.webm".into()]),
        Err(ProjectError::Group(_, ref detail)) if detail.contains("no known duration")
    ));
    assert!(p.groups.is_empty(), "refusals add nothing");
}

#[test]
fn group_time_map_composes_a_retimed_clip() {
    use crate::timeline::{Clip, Segment};
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("20", 320, 240, "30/1", false),
        )
        .expect("asset");
    let mut clip = Clip::new(
        1,
        asset,
        Seconds::from_integer(0),
        Seconds::from_integer(10),
    );
    clip.speed = Seconds::from_integer(2);
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
    let group = p
        .add_group(
            "CAM 3",
            vec![
                MediaPart {
                    asset,
                    group_start: Seconds::from_integer(0),
                    file_start: Seconds::from_integer(0),
                    duration: Seconds::from_integer(4),
                },
                MediaPart {
                    asset,
                    group_start: Seconds::from_integer(5),
                    file_start: Seconds::from_integer(4),
                    duration: Seconds::from_integer(6),
                },
            ],
        )
        .unwrap();
    let map = p.group_time_map(1, 0, group, asset).unwrap();
    assert_eq!(
        map.map(&Seconds::from_integer(1)),
        Some(Seconds::from_integer(2))
    );
    assert_eq!(
        map.map(&Seconds::from_integer(3)),
        Some(Seconds::from_integer(7))
    );
    assert_eq!(
        map.inverse(&Seconds::from_integer(7)),
        Some(Seconds::from_integer(3))
    );
    assert_eq!(map.map(&Seconds::from_integer(5)), None, "timeline end");
}
