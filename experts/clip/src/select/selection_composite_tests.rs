use super::*;

fn single(start: i64, end: i64) -> SelectedClip {
    SelectedClip {
        id: String::new(),
        start: Seconds::from_integer(start),
        end: Seconds::from_integer(end),
        quote: "q".into(),
        reason: "r".into(),
        moments: Vec::new(),
        score: 0.0,
        approved: false,
    }
}

fn composite(moments: &[(i64, i64)]) -> SelectedClip {
    let moments: Vec<SelectedMoment> = moments
        .iter()
        .map(|(start, end)| SelectedMoment {
            start: Seconds::from_integer(*start),
            end: Seconds::from_integer(*end),
            quote: "m".into(),
        })
        .collect();
    SelectedClip {
        id: String::new(),
        start: moments[0].start,
        end: moments[moments.len() - 1].end,
        quote: "q".into(),
        reason: "two-part lesson".into(),
        moments,
        score: 0.0,
        approved: false,
    }
}

fn constraints(composite: bool) -> Constraints {
    Constraints {
        max_clips: 3,
        min_dur: Seconds::from_integer(4),
        max_dur: Seconds::from_integer(60),
        pad: Seconds::from_integer(0),
        composite,
        drop_pauses: false,
    }
}

#[test]
fn a_composite_that_adds_a_moment_replaces_the_overlapping_single() {
    let kept = finalize(
        vec![single(40, 50), composite(&[(10, 20), (40, 50)])],
        &constraints(true),
        None,
        &[],
    );
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].moments.len(), 2, "the join survives: {kept:?}");
    assert_eq!(kept[0].reason, "two-part lesson");
}

#[test]
fn a_composite_wholly_inside_a_single_is_dropped() {
    let kept = finalize(
        vec![single(5, 60), composite(&[(10, 20), (30, 40)])],
        &constraints(true),
        None,
        &[],
    );
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert!(kept[0].moments.is_empty(), "the single stays: {kept:?}");
}

#[test]
fn a_composite_replaces_every_single_it_overlaps() {
    let kept = finalize(
        vec![
            single(10, 20),
            single(40, 50),
            composite(&[(10, 20), (40, 50)]),
        ],
        &constraints(true),
        None,
        &[],
    );
    assert_eq!(kept.len(), 1, "{kept:?}");
    assert_eq!(kept[0].moments.len(), 2);
}
