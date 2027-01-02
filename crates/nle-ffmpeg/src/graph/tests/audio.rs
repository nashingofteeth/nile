//! Audio-post chains: loudnorm, the silence guard and fades.

use super::*;

#[test]
fn audio_post_chains_loudnorm_and_fades_on_the_mix() {
    let mut p = project_with_two_clips();
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    let plan = compile_export(&p).unwrap();
    assert_eq!(plan.duration, Seconds::from_integer(15));
    let g = &plan.graph;
    assert!(
        g.contains("linear=true"),
        "quiet sources get static gain: {g}"
    );
    assert!(g.contains(LOUDNORM_FILTER), "{g}");
    assert!(
        g.contains(&format!("{LOUDNORM_FILTER},aresample=48000")),
        "loudnorm's 192 kHz output is pinned back to the graph rate:\n{g}"
    );
    assert!(
        g.contains(",aresample=48000,aeval=exprs='if(isnan(val(0))+isinf(val(0)),0,val(0))"),
        "digital silence becomes NaN; the guard must follow the resample:\n{g}"
    );
    assert!(
        g.contains("aformat=sample_fmts=fltp:sample_rates=48000:channel_layouts=stereo"),
        "the guard restores the format the AAC encoder wants:\n{g}"
    );
    assert!(g.contains("afade=t=in:st=0:d=0.5"), "{g}");
    // Fade-out starts 0.25 s before the 15 s programme end.
    assert!(g.contains("afade=t=out:st=14.75:d=0.25[aout]"), "{g}");
}

#[test]
fn a_still_graph_ignores_the_sequence_audio_post() {
    let mut p = project_with_two_clips();
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    let command = still_command(&p, Seconds::new(5, 2), false).expect("still graph");
    assert!(
        !command.graph.contains("loudnorm"),
        "a still clears normalize:\n{}",
        command.graph
    );
    assert!(
        !command.graph.contains("afade"),
        "a still clears fades:\n{}",
        command.graph
    );
}

#[test]
fn audio_post_is_skipped_without_an_audio_stream() {
    // A video-only clip is padded with silence; `loudnorm` errors on a
    // digital-silent input, so the chain must not be emitted at all.
    let mut p = project_with_two_clips();
    let silent = p.media[1].id; // b.mp4 has no audio stream
    p.timeline.video_track_mut().unwrap().segments =
        vec![Segment::Clip(nle_core::timeline::Clip::new(
            1,
            silent,
            Seconds::from_integer(0),
            Seconds::from_integer(3),
        ))];
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::from_integer(1),
        fade_out: Seconds::from_integer(1),
    };
    let g = compile_export(&p).unwrap().graph;
    assert!(!g.contains("loudnorm"), "{g}");
    assert!(!g.contains("afade"), "{g}");
}

#[test]
fn audio_post_filter_is_none_by_default_and_strips_the_concat_comma() {
    assert_eq!(
        audio_post_filter(&project_with_two_clips()).expect("flatten"),
        None
    );
    let mut p = project_with_two_clips();
    p.audio = AudioSettings {
        normalize: true,
        fade_in: Seconds::new(1, 2),
        fade_out: Seconds::new(1, 4),
    };
    let filter = audio_post_filter(&p)
        .expect("flatten")
        .expect("the sequence opted in");
    assert!(filter.starts_with(LOUDNORM_FILTER), "{filter}");
    assert!(filter.contains(",aresample=48000"), "{filter}");
    assert!(filter.contains("aeval=exprs="), "{filter}");
    assert!(filter.ends_with("afade=t=out:st=14.75:d=0.25"), "{filter}");
    assert!(
        !filter.starts_with(','),
        "the final mux passes this to -af, not to a label:\n{filter}"
    );
}

#[test]
fn audio_post_is_empty_by_default_and_clamps_long_fades() {
    let zero = Seconds::from_integer(0);
    assert_eq!(
        audio_post_chain(
            &AudioSettings::default(),
            Seconds::from_integer(5),
            true,
            None
        ),
        ""
    );
    let all = AudioSettings {
        normalize: false,
        fade_in: Seconds::from_integer(9),
        fade_out: Seconds::from_integer(9),
    };
    assert_eq!(
        audio_post_chain(&all, Seconds::from_integer(5), true, None),
        ",afade=t=in:st=0:d=5,afade=t=out:st=0:d=5"
    );
    assert!(
        !audio_post_chain(&all, Seconds::from_integer(5), true, None).contains("aeval"),
        "fades alone are safe on silence; no guard is needed"
    );
    // Nothing to fade on a zero-length or silent programme.
    assert_eq!(audio_post_chain(&all, zero, true, None), "");
    assert_eq!(
        audio_post_chain(&all, Seconds::from_integer(5), false, None),
        ""
    );
}

#[test]
fn an_explicit_gain_uses_a_static_volume_and_limiter() {
    let mut p = project_with_two_clips();
    p.audio.normalize = true;
    let filtered = audio_post_filter_with_gain(&p, Some(25.0))
        .expect("flatten")
        .expect("audio post");
    assert!(filtered.contains("volume=25dB"), "{filtered}");
    assert!(
        filtered.contains("alimiter=limit=0.7:level=false"),
        "{filtered}"
    );
    assert!(!filtered.contains("loudnorm"), "{filtered}");
    assert!(filtered.contains("aeval=exprs="), "{filtered}");
}

#[test]
fn loudnorm_pins_the_ebu_r128_speech_target() {
    assert_eq!(LOUDNORM_FILTER, "loudnorm=I=-16:TP=-1.5:LRA=11:linear=true");
}
