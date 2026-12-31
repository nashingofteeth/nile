//! General keyed-effect stack compiler.
//!
//! A clip with no keyframes keeps the static single chain
//! (`Effect::chain` + trailing comma): static crops `exact=1` so odd windows
//! match `Effect::geometry`, and keyed passes (`chain_exact`) also pin
//! `scale` to one thread. Static chains stay single filters rather than
//! byte-frozen filter text; `RENDER_VERSION` tracks proxy hash changes. A clip
//! carrying any keyed effect is compiled as frame-aligned passes: the source
//! is resampled once to the project lattice and at the clip's pixel canvas (2×
//! for deliverables, 1× for previews), split, and each pass selects one frame,
//! resolves the whole stack at that clip-local time with
//! `Effect::resolved_stack` (honoring each effect's origin/ease), and applies
//! the resolved static chain plus the sequence fit. The passes are concatenated and renumbered onto the project
//! frame lattice, so frame count, size and PTS stay contiguous and a cut keeps
//! the same resolved line on both halves.

use nle_core::Seconds;
use nle_core::project::Fit;
use nle_core::timeline::Effect;

use super::CompileError;
use super::filter::{fit_chain_flags, video_setpts};

pub(super) fn has_keyed(effects: &[Effect]) -> bool {
    effects.iter().any(Effect::is_keyed)
}

/// Maximum frame passes one keyed clip stack or adjustment span may compile.
/// Each pass is a split branch with its own resolved filter chain and graph
/// line, so 10,000 bounds split fan-out and `filter_complex` text/memory (tens
/// of MB) without rejecting realistic keyed clips; extreme validated rates
/// otherwise ask for `round(duration * fps)` passes up to `i64::MAX`.
pub(super) const MAX_KEYED_PASSES: i64 = 10_000;

/// `round(duration * fps)` as a bounded pass count for both keyed clip stacks
/// and keyed adjustment spans, refusing before any graph text or split labels
/// are allocated.
pub(super) fn keyed_pass_count(duration: Seconds, fps: Seconds) -> Result<usize, CompileError> {
    let frames =
        nle_core::time::whole_frames(duration, fps).ok_or(CompileError::KeyedPassLimit {
            limit: MAX_KEYED_PASSES,
        })?;
    if frames <= 0 {
        return Err(CompileError::CropSpan);
    }
    if frames > MAX_KEYED_PASSES {
        return Err(CompileError::KeyedPassLimit {
            limit: MAX_KEYED_PASSES,
        });
    }
    usize::try_from(frames).map_err(|_| CompileError::KeyedPassLimit {
        limit: MAX_KEYED_PASSES,
    })
}

/// The inputs one keyed clip graph needs. `canvas` is the source picture box
/// (the asset's probed size when a geometry effect is present, otherwise the
/// output size fallback).
pub(super) struct StackArgs<'a> {
    pub(super) input: usize,
    pub(super) src_start: &'a str,
    pub(super) src_dur: &'a str,
    pub(super) duration: Seconds,
    pub(super) speed: &'a Seconds,
    pub(super) effects: &'a [Effect],
    pub(super) canvas: (u32, u32),
    pub(super) out: (u32, u32),
    pub(super) fit: Fit,
    pub(super) transparent: bool,
    pub(super) alpha: bool,
    pub(super) preview: bool,
    pub(super) fps_s: &'a str,
    pub(super) fps: Seconds,
    pub(super) label: &'a str,
}

/// Compile a clip with at least one keyed effect into the graph chunk that
/// produces `[{label}]` on the project frame lattice.
pub(super) fn keyed_stack_video(args: StackArgs<'_>) -> Result<String, CompileError> {
    if args
        .effects
        .iter()
        .any(|effect| effect.is_keyed() && !effect.key_times_representable(args.duration))
    {
        return Err(CompileError::CropSpan);
    }
    let n = keyed_pass_count(args.duration, args.fps)?;
    // Deliverables supersample the source at 2x so a keyed geometry move has
    // sub-pixel headroom; previews (proxies, stills, monitor) render at 1x.
    let factor: i64 = if args.preview { 1 } else { 2 };
    let (cw, ch) = (
        args.canvas.0.saturating_mul(factor as u32),
        args.canvas.1.saturating_mul(factor as u32),
    );
    let label = args.label;
    let base = format!("{label}_b");
    let mut graph = format!(
        "[{}:v]trim=start={}:duration={},{},fps={},format=yuva420p,scale={cw}:{ch}[{base}];\n",
        args.input,
        args.src_start,
        args.src_dur,
        video_setpts(args.speed),
        args.fps_s,
    );
    if n > 1 {
        let outputs: String = (0..n).map(|i| format!("[{label}_p{i}]")).collect();
        graph.push_str(&format!("[{base}]split={n}{outputs};\n"));
    }
    let fmt = if args.alpha { "yuva420p" } else { "yuv420p" };
    // Each pass renders one frame; pin swscale to one thread so a real clip
    // with hundreds of passes does not exhaust the per-user thread limit.
    let fit = fit_chain_flags(
        args.out.0,
        args.out.1,
        args.fit,
        args.transparent,
        Some("lanczos"),
        Some(1),
    );
    let mut pass_labels = Vec::with_capacity(n);
    for k in 0..n {
        let source = if n > 1 {
            format!("[{label}_p{k}]")
        } else {
            format!("[{base}]")
        };
        let frame = k as i64;
        // Clip-local frame time: the resolved stack is sampled at the frame's
        // own timeline position (origin offsets are applied inside `at`).
        let local = Seconds::from_integer(frame) / args.fps;
        let resolved: Vec<Effect> = Effect::resolved_stack(args.effects, local)
            .into_iter()
            .map(|effect| effect.to_effect())
            .collect();
        let q = format!("{label}_q{k}");
        let chain = Effect::chain_exact_tagged(&resolved, (cw, ch), &q);
        let extra = if chain.is_empty() {
            String::new()
        } else {
            format!("{chain},")
        };
        graph.push_str(&format!(
            "{source}select=eq(n\\,{k}),setpts=PTS-STARTPTS+{k}/({fps_s}*TB),\
             {extra}{fit},setsar=1,format={fmt}[{q}];\n",
            fps_s = args.fps_s,
        ));
        pass_labels.push(format!("[{q}]"));
    }
    let joined = format!("{label}_c");
    if n > 1 {
        graph.push_str(&format!(
            "{}concat=n={n}:v=1:a=0[{joined}];\n",
            pass_labels.concat()
        ));
    } else {
        // Rename the single pass label through the same renumber step below.
        graph.push_str(&format!("{}null[{joined}];\n", pass_labels[0]));
    }
    graph.push_str(&format!(
        "[{joined}]setpts=N/({}*TB)[{label}];\n",
        args.fps_s
    ));
    Ok(graph)
}
