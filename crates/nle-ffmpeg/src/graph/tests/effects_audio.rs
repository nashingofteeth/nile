//! The audio-only master graph must skip the keyed video chain.

use super::*;

/// The monitor's audio master must not render the keyed-crop video chain:
/// black video sources plus the same audio mix.
#[test]
fn audio_only_skips_the_keyed_video_chain() {
    let mut p = Project::new();
    p.fps = Some(Seconds::from_integer(30));
    p.video = Some(VideoSettings {
        width: 320,
        height: 180,
    });
    let (asset, _) = p
        .add_asset(
            "/media/cam.mp4".into(),
            probe_report("4", 320, 180, "30/1", true),
        )
        .expect("asset");
    let mut clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(2));
    clip.effects = vec![Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey {
            at: Seconds::from_integer(0),
            x: 10.0,
            y: 10.0,
            w: 50.0,
            h: 50.0,
            ease: Ease::Linear,
        }],
        origin: Seconds::from_integer(0),
    }];
    p.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];

    let full = compile_export(&p).unwrap().graph;
    let audio = compile_audio_only(&p, None).unwrap().graph;
    assert!(full.contains("crop="), "the export still crops: {full}");
    assert!(
        !audio.contains("crop="),
        "the audio master does not render the keyed crop:\n{audio}"
    );
    assert!(audio.contains("[aout]"), "{audio}");
    assert!(
        audio.contains("atrim=start=0"),
        "the mix still reads the clip's audio:\n{audio}"
    );
}
