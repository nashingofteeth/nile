use super::*;

fn gap(secs: i64) -> Segment {
    Segment::Gap(Gap {
        duration: Seconds::from_integer(secs),
    })
}

#[test]
fn append_spans_coalesces_a_padding_gap_into_a_leading_gap() {
    let mut p = Project::new();
    let ai = p.timeline.add_track(TrackKind::Audio);
    // Appending at 5s pads 0..5, and the run starts with a 3s gap: the two
    // must merge into one 8s gap, not sit adjacent.
    append_spans(&mut p, ai, Seconds::from_integer(5), vec![gap(3), gap(2)]);
    let segs = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(segs, &vec![gap(8), gap(2)], "{segs:?}");
}

#[test]
fn append_spans_keeps_the_padding_when_the_run_leads_with_media() {
    let mut p = Project::new();
    let ai = p.timeline.add_track(TrackKind::Audio);
    let clip = Segment::Clip(Clip::new(
        1,
        1,
        Seconds::from_integer(0),
        Seconds::from_integer(2),
    ));
    append_spans(&mut p, ai, Seconds::from_integer(5), vec![clip.clone()]);
    let segs = &p.timeline.track(ai).unwrap().segments;
    assert_eq!(segs, &vec![gap(5), clip], "{segs:?}");
}

#[test]
fn append_snaps_to_the_project_grid_not_the_source() {
    let file = Seconds::new(60000, 1001); // 59.94 source
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(24)); // 24 fps timeline
    assert_eq!(snap_fps_for(Some(&p), file), Seconds::from_integer(24));
    // A fresh project (no target) uses the source's fps.
    assert_eq!(snap_fps_for(None, file), file);
    // An append target with no fps falls back to the source's.
    assert_eq!(snap_fps_for(Some(&Project::new()), file), file);
}

fn pool(names: &[&str]) -> Project {
    let mut p = Project::new();
    for n in names {
        let (_, _) = p
            .add_asset(PathBuf::from(n), RawProbe::default())
            .expect("asset");
    }
    p
}

// Only exact tiers bind when several candidates contain the needle —
// a first-match would pick by pool order, not by evidence.
#[test]
fn fuzzy_matches_must_be_unique() {
    let p = pool(&["/media/red_a.mp4", "/media/red_b.mp4"]);
    assert_eq!(match_asset(&p, "red_a"), Some(1));
    assert_eq!(match_asset(&p, "red"), None, "two contain 'red'");
}

// A filename match is stronger evidence than a stem match.
#[test]
fn a_filename_beats_a_stem_match() {
    let p = pool(&["/media/red.mkv", "/media/red.mp4"]);
    assert_eq!(
        match_asset(&p, "red.mp4"),
        Some(2),
        "the .mp4, not the .mkv"
    );
}

// ... but an ambiguous exact match is refused by the same rule the
// fuzzy tier follows.
#[test]
fn an_ambiguous_exact_name_stays_unresolved() {
    let p = pool(&["/a/red.mp4", "/b/red.mp4"]);
    assert_eq!(match_asset(&p, "red.mp4"), None, "two files named red.mp4");
    let p = pool(&["/a/red.mp4", "/b/red.mkv"]);
    assert_eq!(match_asset(&p, "red"), None, "two stems are 'red'");
}

#[test]
fn a_generic_reel_stays_unresolved() {
    // AX is a substring of unrelated stems; without hints it must not
    // silently bind any of them (This was the "taxi" trap: reel AX +
    // taxi.mp4 pooled resolves... nothing, and import-edl says so.)
    let p = pool(&["/media/taxi.mp4"]);
    assert_eq!(match_asset(&p, "AX"), None);
    assert_eq!(match_asset(&p, "ax"), None);
}

#[test]
fn unique_fuzzy_and_exact_hint_still_bind() {
    let p = pool(&["/media/red_only.mp4"]);
    assert_eq!(match_asset(&p, "red"), Some(1), "unique substring");
    // A whole-path SOURCE FILE hint matches its basename stem.
    let p = pool(&["/media/blue.mp4"]);
    assert_eq!(match_asset(&p, "/media/blue.mp4"), Some(1));
}

#[test]
fn an_empty_needle_never_fuzzy_matches() {
    let p = pool(&["/media/a.mp4", "/media/b.mp4"]);
    assert_eq!(match_asset(&p, ""), None);
}

#[test]
fn ambiguous_exact_matches_do_not_fall_through_to_fuzzy() {
    let p = pool(&["/a/red.mp4", "/b/red.mp4", "/c/red.mkv"]);
    assert_eq!(
        match_asset(&p, "red.mp4"),
        None,
        "an ambiguous exact filename must not bind the unrelated stem/fuzzy tier"
    );
}
