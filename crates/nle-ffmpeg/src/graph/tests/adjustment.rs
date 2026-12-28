//! Adjustment layers through the graph compiler: multi-track forcing,
//! transparent stand-ins, static and keyed passes and hostile refusal.

use super::*;

fn adjustment(id: u32, dur: i64, effects: Vec<Effect>) -> Segment {
    Segment::Adjustment(AdjustmentSegment {
        id,
        duration: Seconds::from_integer(dur),
        effects,
    })
}

#[test]
fn an_adjustment_forces_the_multitrack_graph_with_a_transparent_standin() {
    let mut p = project_with_two_clips();
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![
        Segment::Gap(Gap {
            duration: Seconds::from_integer(1),
        }),
        adjustment(50, 3, vec![Effect::eq(-0.2, 1.0, 0.0)]),
        Segment::Gap(Gap {
            duration: Seconds::from_integer(2),
        }),
    ];
    let plan = compile_export(&p).expect("adjustment compiles");
    let g = &plan.graph;
    assert!(g.contains("vbase_adj"), "black canvas seeded:\n{g}");
    assert!(g.contains("adj_ov"), "tracks composite incrementally:\n{g}");
    assert!(
        g.contains("color=c=black@0.0:s=1920x1080:r=30/1:d=3"),
        "transparent stand-in for the adjustment span:\n{g}"
    );
    // The effect chain applies to the composite during only the span.
    assert!(g.contains("trim=start=1:duration=3"), "{g}");
    assert!(
        g.contains("eq=brightness=-0.2:contrast=1:saturation=0"),
        "{g}"
    );
    assert!(
        g.contains("concat=n=3:v=1:a=0"),
        "before/during/after splice:\n{g}"
    );
    assert!(g.contains("format=yuv420p[vout]"), "{g}");
}

#[test]
fn an_adjustment_on_a_single_video_track_still_leaves_the_classic_path() {
    let mut p = project_with_two_clips();
    p.timeline.video_track_mut().unwrap().segments = vec![
        Segment::Clip(Clip::new(
            1,
            1,
            Seconds::from_integer(0),
            Seconds::from_integer(3),
        )),
        adjustment(2, 2, vec![Effect::eq(0.0, 1.0, 0.8)]),
    ];
    let plan = compile_export(&p).expect("single track adjustment compiles");
    assert!(
        plan.graph.contains("vbase_adj"),
        "classic concat cannot apply an adjustment:\n{}",
        plan.graph
    );
    assert!(
        plan.graph
            .contains("eq=brightness=0:contrast=1:saturation=0.8")
    );
    assert!(plan.graph.contains("overlay=format=auto"), "{}", plan.graph);
}

#[test]
fn keyed_adjustment_effects_compile_frame_passes_on_the_output_canvas() {
    let mut p = project_with_two_clips();
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            50.0,
            0.0,
            50.0,
            100.0,
            Ease::Smoothstep,
        )],
        origin: Seconds::from_integer(0),
    };
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![adjustment(60, 2, vec![crop])];
    let plan = compile_export(&p).expect("keyed adjustment compiles");
    let g = &plan.graph;
    assert!(g.contains("adj60_kbase"), "keyed span base:\n{g}");
    // Two seconds at 30 fps = 60 passes; the resolved crop is on the output
    // canvas (50% of 1920 = 960), with exact crop for odd windows.
    assert!(g.contains("select=eq(n\\,0)"), "{g}");
    assert!(g.contains("select=eq(n\\,59)"), "{g}");
    assert!(g.contains("crop=960:1080:960:0:exact=1"), "{g}");
    assert!(g.contains("adj60_kout"), "{g}");
    assert!(g.contains("concat=n=60:v=1:a=0[adj60_kjoined]"), "{g}");
}

#[test]
fn a_keyed_adjustment_below_an_upper_track_pins_the_frame_rate() {
    let mut p = project_with_two_clips();
    let crop = Effect::Crop {
        x: 0.0,
        y: 0.0,
        w: 100.0,
        h: 100.0,
        keys: vec![CropKey::of(
            Seconds::from_integer(1),
            50.0,
            0.0,
            50.0,
            100.0,
            Ease::Linear,
        )],
        origin: Seconds::from_integer(0),
    };
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![adjustment(60, 2, vec![crop])];
    // An empty upper video track still overlays after the adjustment.
    p.timeline.add_track(TrackKind::Video);
    let plan = compile_export(&p).expect("keyed adjustment compiles");
    let g = &plan.graph;
    assert!(
        g.contains("setpts=N/(30/1*TB),fps=30/1[adj60_kout]"),
        "keyed output pins fps before upper overlays:\n{g}"
    );
    assert!(
        g.contains("overlay=format=auto[adj_ov"),
        "upper video track composites after the adjustment:\n{g}"
    );
}

#[test]
fn an_adjustment_on_an_audio_track_is_refused_at_compile() {
    let mut p = project_with_two_clips();
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![adjustment(70, 1, Vec::new())];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::AdjustmentOnAudioTrack)
    ));
}

#[test]
fn a_project_without_adjustments_never_uses_adjustment_emission() {
    let p = project_with_two_video_tracks();
    let plan = compile_export(&p).expect("plain project compiles");
    assert!(!plan.graph.contains("vbase_adj"));
    assert!(!plan.graph.contains("adj"));
    assert!(!plan.graph.contains("adjust"));
}

#[test]
fn image_matte_tags_are_unique_in_adjustment_and_keyed_passes() {
    use nle_core::testing::TestProject;
    use nle_core::timeline::{ImageMatteKey, ImageMatteParams};
    let mut p = project_with_two_clips();
    let ti = p.timeline.add_track(TrackKind::Video);
    p.timeline.tracks[ti].segments = vec![adjustment(
        50,
        3,
        vec![Effect::image_matte("/masks/adjust.png".into())],
    )];
    let g = compile_export(&p).unwrap().graph;
    assert!(g.contains("[adj50_p0_im0_pre]"), "{g}");

    let mut q = TestProject::new().with_canvas(320, 180).with_fps("1");
    let asset = q.add_media("/media/cam.mp4", probe_report("2", 320, 180, "30/1", false));
    let clip = Clip::new(1, asset, Seconds::from_integer(0), Seconds::from_integer(1));
    q.timeline.video_track_mut().unwrap().segments = vec![Segment::Clip(clip)];
    let ti = q.timeline.add_track(TrackKind::Video);
    q.timeline.tracks[ti].segments = vec![adjustment(
        60,
        2,
        vec![Effect::ImageMatte {
            path: "/masks/a.png".into(),
            channel: nle_core::timeline::ImageMatteChannel::Luma,
            invert: false,
            keys: vec![ImageMatteKey::new(
                Seconds::from_integer(1),
                Ease::Linear,
                ImageMatteParams::new("/masks/b.png"),
            )],
            origin: Seconds::from_integer(0),
        }],
    )];
    let g = compile_export(&q.into_project()).unwrap().graph;
    assert!(g.contains("[adj60_kq0_im0_pre]"), "{g}");
    assert!(g.contains("[adj60_kq1_im0_pre]"), "{g}");
}
