//! Behaviour: one-shot CLI edits use the shared media-frame/seam landing.

mod common;

use common::*;

#[test]
fn cli_one_shot_edits_follow_media_frame_and_delete_seam() {
    let s = Sandbox::new();
    s.local_base(); // red 0..2, green 2..4, blue 4..6
    s.ok(&["seek", "1"]);
    s.ok(&["trim-in", "--at", "1", "--ripple"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("show JSON");
    assert_eq!(
        project["sequences"][0]["playhead"], "0/1",
        "trim-in follows the media frame: {project}"
    );

    let s = Sandbox::new();
    s.local_base();
    s.ok(&["seek", "3"]);
    s.ok(&["delete", "--at", "3", "--ripple"]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("show JSON");
    assert_eq!(
        project["sequences"][0]["playhead"], "2/1",
        "ripple delete lands on the seam: {project}"
    );
}

#[test]
fn cli_extend_follows_the_media_frame_not_the_committed_edge() {
    let s = Sandbox::new();
    s.local_base(); // red 0..2, green 2..4, blue 4..6
    s.ok(&["seek", "3.5"]);
    // Ripple-extending red's tail to 3 shifts green from 2..4 to 3..5, so the
    // playhead at source 1.5 in green lands at 4.5, not the committed edge 3.
    s.ok(&[
        "extend", "--clip", "1", "--edge", "out", "--to", "3", "--ripple",
    ]);
    let project: serde_json::Value =
        serde_json::from_str(&s.ok(&["show", "--json"])).expect("show JSON");
    assert_eq!(
        project["sequences"][0]["playhead"], "9/2",
        "Extend follows the shared media anchor, not the committed edge: {project}"
    );
}
