//! Text segments through the graph compiler: drawtext lowering, transparent
//! vs opaque backgrounds, and font/path refusals.

use super::*;
use nle_core::timeline::{Rgb, TextAlign, TextPosition, TextSegment, TextStyle};

fn system_font() -> String {
    super::super::text::SYSTEM_FONTS
        .iter()
        .copied()
        .find(|p| std::path::Path::new(p).is_file())
        .unwrap_or("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
        .to_string()
}

fn text(id: u32, dur: i64, text: &str, style: TextStyle) -> Segment {
    Segment::Text(TextSegment {
        id,
        duration: Seconds::from_integer(dur),
        text: text.into(),
        style,
    })
}

fn style() -> TextStyle {
    TextStyle {
        size_pct: 10,
        color: Rgb {
            r: 255,
            g: 255,
            b: 255,
        },
        background: None,
        box_color: None,
        align: TextAlign::Center,
        position: TextPosition::Center,
        font: Some(system_font()),
    }
}

#[test]
fn a_single_text_track_routes_through_the_multi_track_graph() {
    let mut p = project_with_two_clips();
    let track = p.timeline.video_track_mut().unwrap();
    track.segments = vec![text(1, 2, "Hello", style())];
    let plan = compile_export(&p).expect("text compiles");
    assert_eq!(plan.texts.len(), 1);
    let payload = &plan.texts[0];
    assert_eq!(payload.text, "Hello");
    assert_eq!(payload.font, system_font());
    assert!(plan.graph.contains("drawtext="), "{}", plan.graph);
    assert!(
        plan.graph
            .contains(&format!("textfile={}", payload.text_token)),
        "{}",
        plan.graph
    );
    assert!(
        plan.graph
            .contains(&format!("fontfile={}", payload.font_token)),
        "{}",
        plan.graph
    );
    assert!(plan.graph.contains("expansion=none"), "{}", plan.graph);
    assert!(
        plan.graph.contains("color=c=black@0.0:s=1920x1080"),
        "{}",
        plan.graph
    );
    assert!(plan.graph.contains("fontsize=108"), "{}", plan.graph);
    // Forced off the classic concat path: the multi-track final format.
    assert!(
        plan.graph.contains("format=yuv420p[vout]"),
        "{}",
        plan.graph
    );
}

#[test]
fn a_text_over_picture_is_an_upper_layer_with_alpha_and_silence() {
    let mut p = project_with_two_clips();
    let font = system_font();
    let ti = p.timeline.add_track(TrackKind::Video);
    let mut s = style();
    s.font = Some(font);
    s.align = TextAlign::Right;
    s.position = TextPosition::Bottom;
    s.box_color = Some(Rgb { r: 0, g: 0, b: 0 });
    p.timeline.tracks[ti].segments = vec![text(50, 2, "On top", s)];
    let plan = compile_export(&p).expect("upper text compiles");
    assert!(plan.graph.contains("overlay=format=auto"), "{}", plan.graph);
    assert!(
        plan.graph.contains("x=w-text_w:y=h-text_h"),
        "{}",
        plan.graph
    );
    assert!(plan.graph.contains("text_align=right"), "{}", plan.graph);
    assert!(
        plan.graph.contains("box=1:boxcolor=0x000000"),
        "{}",
        plan.graph
    );
    // The text layer ends with yuva420p (alpha overlay) and its audio is
    // padded with silence.
    let line = plan
        .graph
        .lines()
        .find(|l| l.contains("drawtext="))
        .expect("drawtext line");
    assert!(line.ends_with(",format=yuva420p[v1_0];"), "{line}");
    assert!(plan.graph.contains("anullsrc="), "{}", plan.graph);
}

#[test]
fn an_opaque_background_is_a_full_frame_card() {
    let mut p = project_with_two_clips();
    p.timeline.video_track_mut().unwrap().segments = vec![text(
        1,
        2,
        "Card",
        TextStyle {
            background: Some(Rgb {
                r: 16,
                g: 32,
                b: 48,
            }),
            ..style()
        },
    )];
    let plan = compile_export(&p).expect("card compiles");
    assert!(
        plan.graph.contains("color=c=0x102030:s=1920x1080"),
        "{}",
        plan.graph
    );
}

#[test]
fn a_missing_explicit_font_is_a_clear_compile_error() {
    let mut p = project_with_two_clips();
    let mut s = style();
    s.font = Some("/definitely/not/a/font.ttf".into());
    p.timeline.video_track_mut().unwrap().segments = vec![text(1, 2, "Hello", s)];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::MissingFont(path)) if path == "/definitely/not/a/font.ttf"
    ));
}

#[test]
fn a_project_without_text_keeps_the_classic_concat_graph() {
    let p = project_with_two_clips();
    let plan = compile_export(&p).expect("plain clips compile");
    assert!(plan.texts.is_empty());
    assert!(!plan.graph.contains("drawtext"));
    // Classic single-video: `[vout]` is the concat output itself, not the
    // multi-track `format=yuv420p[vout]` tail.
    assert!(
        plan.graph.contains("concat=n=3:v=1:a=0[vout]"),
        "{}",
        plan.graph
    );
    assert!(!plan.graph.contains("overlay"), "{}", plan.graph);
}

#[test]
fn a_text_on_an_audio_track_is_refused_at_compile() {
    let mut p = project_with_two_clips();
    let ti = p.timeline.add_track(TrackKind::Audio);
    p.timeline.tracks[ti].segments = vec![text(60, 2, "nope", style())];
    assert!(matches!(
        compile_export(&p),
        Err(CompileError::TextOnAudioTrack)
    ));
}

#[test]
fn audio_only_compile_ignores_text_without_resolving_a_font() {
    let mut p = project_with_two_clips();
    let mut s = style();
    s.font = Some("/definitely/not/a/font.ttf".into());
    p.timeline.video_track_mut().unwrap().segments = vec![text(1, 2, "Hello", s)];
    let plan = compile_audio_only(&p, None).expect("audio master skips text");
    assert!(plan.texts.is_empty());
    assert!(!plan.graph.contains("drawtext"), "{}", plan.graph);
}
