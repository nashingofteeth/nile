//! Shared filter fragments: output constants, retime, audio post.
//!
//! The classic single-track and the multi-track graph speak the same stages,
//! so these live once: `video_setpts`/`audio_atempo` are no-ops at 1× (the
//! byte-identical fast path depends on that), and `audio_post_chain` is empty
//! unless the sequence opts in and the programme has audio material.

use nle_core::timeline::{Segment, TrackKind};
use nle_core::{AudioSettings, Fit, FlattenError, Project, Seconds, format_seconds};

/// The step that maps a clip layer onto the canvas.
///
/// `Stretch` is the historical `scale=w:h` and stays byte-identical.
/// `Contain` pads (transparent on an upper layer, so it does not occlude the
/// tracks below); `Cover` scales up and centre-crops.
pub(super) fn fit_chain(w: u32, h: u32, fit: Fit, transparent: bool) -> String {
    fit_chain_flags(w, h, fit, transparent, None, None)
}

/// [`fit_chain`] with an explicit swscale `flags` (`lanczos` for a keyed
/// crop's supersampled window). The ordinary export path keeps `None` so its
/// pixels stay byte-identical.
pub(super) fn fit_chain_flags(
    w: u32,
    h: u32,
    fit: Fit,
    transparent: bool,
    flags: Option<&str>,
    threads: Option<u32>,
) -> String {
    let flags = flags
        .map(|value| format!(":flags={value}"))
        .unwrap_or_default();
    let threads = threads
        .map(|value| format!(":threads={value}"))
        .unwrap_or_default();
    match fit {
        Fit::Stretch => format!("scale={w}:{h}{flags}{threads}"),
        Fit::Contain => format!(
            "scale={w}:{h}{flags}:force_original_aspect_ratio=decrease{threads},\
             pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color={}",
            if transparent { "black@0.0" } else { "black" }
        ),
        Fit::Cover => format!(
            "scale={w}:{h}{flags}:force_original_aspect_ratio=increase{threads},crop={w}:{h}"
        ),
    }
}

/// The sample rate of every rendered mix: 48 kHz.
pub const AUDIO_RATE: u32 = 48_000;
/// The channel layout of every rendered mix: stereo.
pub const AUDIO_LAYOUT: &str = "stereo";

/// EBU R128 target for speech-first delivery: -16 LUFS integrated, -1.5 dBTP
/// true peak, LRA 11 (streaming-normal, not the -23 LUFS broadcast spec).
/// `linear=true` keeps the gain static when the programme can reach the
/// target within the true-peak ceiling, avoiding the slow gain pumping of
/// one-pass dynamic mode on quiet speech; genuinely variable programmes fall
/// back to loudnorm's dynamic behaviour.
pub const LOUDNORM_FILTER: &str = "loudnorm=I=-16:TP=-1.5:LRA=11:linear=true";

/// `loudnorm` measures a digital-silent programme as -inf and emits NaN (or
/// ±inf) samples, which the AAC encoder refuses. Scrub non-finite samples to
/// zero after the resample, before a fade can multiply them (NaN × 0 is still
/// NaN). `aeval` is per-sample; `aformat` restores the planar float format the
/// encoder wants. The mix is always stereo (`AUDIO_LAYOUT`), so there are two
/// channel expressions.
fn silence_guard() -> String {
    format!(
        "aeval=exprs='if(isnan(val(0))+isinf(val(0)),0,val(0))\
|if(isnan(val(1))+isinf(val(1)),0,val(1))',\
aformat=sample_fmts=fltp:sample_rates={AUDIO_RATE}:channel_layouts={AUDIO_LAYOUT}"
    )
}

/// The video retime stage. At 1× this is exactly the old
/// `setpts=PTS-STARTPTS`, so the simple-case graph stays byte-identical.
pub(super) fn video_setpts(speed: &Seconds) -> String {
    if *speed == Seconds::from_integer(1) {
        "setpts=PTS-STARTPTS".to_string()
    } else {
        format!("setpts=(PTS-STARTPTS)/{}", format_seconds(speed))
    }
}

/// The audio retime stage (empty at 1×). `atempo` only accepts a limited
/// factor range, so an extreme speed (e.g. 0.4×) is split into a chain.
pub(super) fn audio_atempo(speed: &Seconds) -> String {
    if *speed == Seconds::from_integer(1) {
        return String::new();
    }
    let mut f = secs_f64(speed);
    let mut parts: Vec<f64> = Vec::new();
    while f < 0.5 {
        parts.push(0.5);
        f /= 0.5;
    }
    while f > 2.0 {
        parts.push(2.0);
        f /= 2.0;
    }
    parts.push(f);
    parts
        .iter()
        .map(|p| format!(",atempo={}", trim_f64(*p)))
        .collect()
}

/// Compact decimal for a filter factor (avoids trailing zeros).
fn trim_f64(v: f64) -> String {
    let s = format!("{v:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Does any contributing track hold a source with an audio stream? A
/// video-only programme is padded with silence, and `loudnorm` errors on a
/// fully digital silent input, so audio post is skipped when there is nothing
/// to shape. `tracks_only` ignores video-track sound, matching export.
pub(super) fn has_audio_material(project: &Project, tracks_only: bool) -> bool {
    project
        .timeline
        .tracks
        .iter()
        .filter(|track| !track.muted && (!tracks_only || track.kind == TrackKind::Audio))
        .flat_map(|track| track.segments.iter())
        .any(|segment| match segment {
            Segment::Clip(clip) => project
                .asset(clip.asset)
                .is_some_and(|asset| asset.probe.has_audio()),
            Segment::Transition(tr) => [&tr.a, &tr.b].iter().any(|side| {
                side.asset()
                    .and_then(|id| project.asset(id))
                    .is_some_and(|asset| asset.probe.has_audio())
            }),
            Segment::Gap(_) | Segment::Text(_) | Segment::Adjustment(_) | Segment::Sequence(_) => {
                false
            }
        })
}

/// The sequence's audio-post filters, appended to the final mixed chain.
/// Empty when the sequence opts out — the classic graph stays byte-identical.
/// Normalize is followed by the silence guard (see `silence_guard`); fades are
/// clamped to the programme length, so `st` is never negative even when a
/// setting outlives the clip it was set for.
pub(super) fn audio_post_chain(
    audio: &AudioSettings,
    duration: Seconds,
    audible: bool,
    gain_db: Option<f64>,
) -> String {
    if !audible {
        return String::new();
    }
    let mut chain = String::new();
    if let Some(gain) = gain_db {
        // The explicit pre-gain workflow: one static volume plus a true-peak
        // limiter. It does not follow the programme, so quiet speech does not
        // pump; `--gain-db` is the escape hatch for sources loudnorm's linear
        // mode cannot help.
        chain.push_str(&format!(
            ",volume={}dB,alimiter=limit=0.7:level=false",
            trim_f64(gain)
        ));
        chain.push(',');
        chain.push_str(&silence_guard());
    } else if audio.normalize {
        chain.push(',');
        chain.push_str(LOUDNORM_FILTER);
        // `loudnorm` upsamples its output to 192 kHz; pin the mix back to the
        // graph's 48 kHz so the encoder and the monitor see one rate. A
        // fades-only chain is already 48 kHz and needs no resample.
        chain.push_str(",aresample=48000");
        // A silent-but-present stream reaches loudnorm (the structural gate
        // only sees the stream), so scrub its non-finite output to silence
        // before the fades; otherwise the AAC encoder rejects the export.
        chain.push(',');
        chain.push_str(&silence_guard());
    }
    let zero = Seconds::from_integer(0);
    let total = secs_f64(&duration).max(0.0);
    if audio.fade_in > zero && total > 0.0 {
        let d = secs_f64(&audio.fade_in).min(total);
        chain.push_str(&format!(",afade=t=in:st=0:d={}", trim_f64(d)));
    }
    if audio.fade_out > zero && total > 0.0 {
        let d = secs_f64(&audio.fade_out).min(total);
        let start = (total - d).max(0.0);
        chain.push_str(&format!(
            ",afade=t=out:st={}:d={}",
            trim_f64(start),
            trim_f64(d)
        ));
    }
    chain
}

/// The same chain as an `-af` argument for a caller that joins audio first
/// (the chunk scheduler's final mux). `Ok(None)` when the sequence opts out or
/// there is no audio material to shape; nested flatten refusals propagate
/// typed instead of looking like an opted-out sequence.
pub fn audio_post_filter(project: &Project) -> Result<Option<String>, FlattenError> {
    audio_post_filter_with_gain(project, None)
}

/// [`audio_post_filter`] with an explicit static gain (the chunked export's
/// final mux uses the gain measured for the whole programme).
pub fn audio_post_filter_with_gain(
    project: &Project,
    gain_db: Option<f64>,
) -> Result<Option<String>, FlattenError> {
    let flat = super::flattened_project(project)?;
    let project = flat.as_ref();
    let chain = audio_post_chain(
        &project.audio,
        project.timeline.end(),
        has_audio_material(
            project,
            project.audio_source == nle_core::AudioSource::Tracks,
        ),
        gain_db,
    );
    let chain = chain.strip_prefix(',').unwrap_or(&chain);
    Ok((!chain.is_empty()).then(|| chain.to_string()))
}

pub(super) fn secs_f64(t: &Seconds) -> f64 {
    *t.numer() as f64 / *t.denom() as f64
}
