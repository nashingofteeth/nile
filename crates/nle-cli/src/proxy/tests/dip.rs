use super::super::key::proxy_hash;
use super::*;
use nle_core::timeline::{Segment, Transition, TransitionKind, TransitionSource};

#[test]
fn proxy_hash_tracks_a_dip_color() {
    let secs = Seconds::from_integer;
    let mut p = Project::new();
    p.fps = Some(secs(30));
    p.video = Some(nle_core::VideoSettings {
        width: 320,
        height: 240,
    });
    let (a, _) = p
        .add_asset("/media/red.mp4".into(), probe_size(320, 240))
        .expect("asset");
    let dip = |color| {
        Segment::Transition(Transition {
            id: 3,
            dur: secs(1),
            kind: TransitionKind::Dip { color },
            a: TransitionSource::Clip {
                asset: a,
                src_in: secs(0),
                src_out: secs(1),
                effects: Vec::new(),
                owner: None,
            },
            b: TransitionSource::Clip {
                asset: a,
                src_in: secs(1),
                src_out: secs(2),
                effects: Vec::new(),
                owner: None,
            },
        })
    };
    let white = dip(nle_core::timeline::Rgb::WHITE);
    let black = dip(nle_core::timeline::Rgb::BLACK);
    assert_eq!(
        proxy_hash(&p, &white, 320, 240),
        proxy_hash(&p, &white, 320, 240),
        "stable for the same color"
    );
    assert_ne!(
        proxy_hash(&p, &white, 320, 240),
        proxy_hash(&p, &black, 320, 240),
        "the dip color changes the proxy key"
    );
}
