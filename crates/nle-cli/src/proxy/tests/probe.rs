//! Cache keys must move when a pooled asset's probe changes.

use super::*;

/// The graph reads probe flags (audio present, still, size), so a hand-edited
/// pool entry must not reuse a render keyed before the change.
#[test]
fn proxy_hash_tracks_the_asset_probe() {
    let mut p = Project::new();
    let (asset, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let mut c = clip();
    if let Segment::Clip(cl) = &mut c {
        cl.asset = asset;
    }
    let before = proxy_hash(&p, &c, 320, 240);
    p.media[0].probe.streams.clear();
    assert_ne!(
        proxy_hash(&p, &c, 320, 240),
        before,
        "a probe change invalidates the proxy"
    );
}
