use super::*;

#[test]
fn last_frame_fallback_picks_the_closest_rational_below_end() {
    let m = i64::MAX;
    // end = 1/2 at fps = i64::MAX/1: predecessor in the bounded grid is
    // (m-1)/(2m) = ((m-1)/2)/m, not a multiple-of-denominator fallback.
    let mut p = sample_project();
    p.timeline.tracks[0].segments = vec![Segment::Gap(Gap {
        duration: Seconds::new(1, 2),
    })];
    p.fps = Some(Seconds::from_integer(m));
    assert_eq!(p.last_frame(), Seconds::new((m - 1) / 2, m));

    // end = 1/(m-1), fps = m/1: the exact inset is below the grid, and the
    // closest positive rational below end is 1/m (never 0).
    p.timeline.tracks[0].segments = vec![Segment::Gap(Gap {
        duration: Seconds::new(1, m - 1),
    })];
    p.fps = Some(Seconds::from_integer(m));
    assert_eq!(p.last_frame(), Seconds::new(1, m));
}
