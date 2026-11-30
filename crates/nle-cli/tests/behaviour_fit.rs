//! Behaviour: the sequence fit modes on a real export.
//!

mod common;

use common::*;

/// `contain` letterboxes a 4:3 source on a 9:16 canvas; `cover` fills it.
/// The base fixture's first clip is solid red, so the corners are decisive.
#[test]
fn fit_contain_letterboxes_and_cover_fills() {
    let s = Sandbox::new();
    s.base();
    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Contain", "--size", "180x320", "--fit",
        "contain",
    ]);
    s.ok(&["sequence", "use", "2"]);
    s.export("contain.mp4");
    let bar = pixel_at(&s, "contain.mp4", 0, 0, 0);
    let centre = pixel_at(&s, "contain.mp4", 0, 90, 160);
    assert!(bar.iter().all(|&c| c < 12), "top bar is black: {bar:?}");
    assert!(
        centre[0] > 200 && centre[1] < 60,
        "centre is red: {centre:?}"
    );

    s.ok(&[
        "sequence", "derive", "--from", "1", "--name", "Cover", "--size", "180x320", "--fit",
        "cover",
    ]);
    s.ok(&["sequence", "use", "3"]);
    s.export("cover.mp4");
    let corner = pixel_at(&s, "cover.mp4", 0, 0, 0);
    let centre = pixel_at(&s, "cover.mp4", 0, 90, 160);
    assert!(
        corner[0] > 200 && corner[1] < 60,
        "cover has no bar at the corner: {corner:?}"
    );
    assert!(
        centre[0] > 200 && centre[1] < 60,
        "centre is red: {centre:?}"
    );
}
