//! Behaviour: nested sequences preview through the flatten resolver, and
//! editing a child invalidates the parent proxy cache.

use nle_store::prelude::*;
mod common;

use common::*;
use nle_core::timeline::{Effect, NestedSequence, Segment};
use nle_core::{Project, Seconds};

fn secs(n: i64) -> Seconds {
    Seconds::from_integer(n)
}

fn edl_entries(url: &str) -> Vec<String> {
    url.trim()
        .strip_prefix("edl://")
        .expect("an edl:// URL")
        .split(';')
        .map(str::to_owned)
        .collect()
}

#[test]
fn nested_edl_serves_trimmed_raw_child_and_editing_child_invalidates_parent_proxy() {
    let s = Sandbox::new();
    s.base(); // red 0..2, green 2..4, blue 4..6
    let path = s.file(P);
    let mut p = Project::load(&path).expect("load base");
    let fps = p.fps;
    let video = p.video.clone();
    let child = p.add_sequence("Child", fps, video).expect("child sequence");
    p.sequence_mut(child).unwrap().timeline.tracks = p.timeline.tracks.clone();
    p.timeline.tracks[0].segments = vec![Segment::Sequence(NestedSequence::new(
        1,
        child,
        secs(1),
        secs(5),
    ))];
    p.save(&path).expect("save nested project");

    // A plain raw nested window serves EDL directly with the child window
    // trim applied (red source 1..2, green 0..2, blue 0..1).
    let raw = s.ok(&["edl"]);
    assert!(!raw.contains("/cache/proxy/"), "{raw}");
    let entries = edl_entries(&raw);
    assert_eq!(entries.len(), 3, "{entries:?}");
    assert!(
        entries[0].contains("red.mp4") && entries[0].ends_with(",1,1"),
        "trimmed red: {}",
        entries[0]
    );
    assert!(
        entries[1].contains("green.mp4") && entries[1].ends_with(",0,2"),
        "green: {}",
        entries[1]
    );
    assert!(
        entries[2].contains("blue.mp4") && entries[2].ends_with(",0,1"),
        "trimmed blue: {}",
        entries[2]
    );

    // Add an effect to the child's first clip: the monitor proxies it.
    let mut p = Project::load(&path).expect("reload");
    if let Segment::Clip(c) = &mut p.sequence_mut(child).unwrap().timeline.tracks[0].segments[0] {
        c.effects = vec![Effect::eq(0.1, 1.0, 1.0)];
    }
    p.save(&path).expect("save effect");
    let first = s.ok(&["edl"]);
    let first_entries = edl_entries(&first);
    assert!(
        first_entries[0].contains("/cache/proxy/"),
        "nested effect clip is proxied: {:?}",
        first_entries[0]
    );
    let proxy_dir = s.cache_dir().join("proxy");
    let count = |dir: &std::path::Path| {
        std::fs::read_dir(dir)
            .map(|entries| entries.filter_map(Result::ok).count())
            .unwrap_or(0)
    };
    assert_eq!(count(&proxy_dir), 1, "one nested proxy cached");

    // Edit an unrelated raw child clip (green shortens) while the red effect
    // slice stays identical; the dependency digest must still invalidate the
    // parent's cached red proxy instead of serving stale nested frames.
    let mut p = Project::load(&path).expect("reload");
    if let Segment::Clip(c) = &mut p.sequence_mut(child).unwrap().timeline.tracks[0].segments[1] {
        c.asset_out = Seconds::new(3, 2);
    }
    p.save(&path).expect("save child trim");
    let second = s.ok(&["edl"]);
    let second_entries = edl_entries(&second);
    assert!(
        second_entries[0].contains("/cache/proxy/"),
        "edited child still proxies: {:?}",
        second_entries[0]
    );
    assert_ne!(
        second_entries[0], first_entries[0],
        "editing the nested child invalidates the parent proxy entry"
    );
    assert_eq!(
        count(&proxy_dir),
        2,
        "a fresh proxy is rendered instead of reusing the stale one"
    );
}
