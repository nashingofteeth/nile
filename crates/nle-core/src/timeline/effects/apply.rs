//! Effect filter chains and the picture tracker: `Effect::chain`,
//! `Effect::chain_exact`, `Effect::geometry`, `Effect::masks` and the
//! per-effect filter builder `Effect::apply` live here so the model file
//! stays within its line budget.
//!
//! The picture box is threaded through every effect so `scale` resizes the
//! current box about its centre, `crop` selects a window inside it, `matte`
//! masks an ellipse inside it, `image-matte` multiplies alpha by an image
//! mask, and colour effects leave it alone. Anything
//! outside the box is transparent, so a lower track shows through (black when
//! none does — the classic single-track graph drops alpha at the end).

use super::super::geometry::{
    EffectGeometry, EllipseMask, Picture, crop_content, offset_content, scale_content,
};
use super::super::keyframe::{EQ_TEMPERATURE_NEUTRAL, ImageMatteChannel};
use super::Effect;

impl Effect {
    /// The ffmpeg filters for a whole chain, comma-joined (empty when nothing
    /// renders). The picture box is threaded through: `scale` resizes the
    /// current box about its centre, `crop` selects a window inside it, and colour
    /// effects leave it alone. Anything outside the box is transparent, so a
    /// lower track shows through (black when none does — the classic
    /// single-track graph drops alpha at the end).
    pub fn chain(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, false, "fx")
    }

    /// [`Effect::chain`] with a graph-unique `tag` for streams that need labels
    /// (image matte): callers in a filter graph pass the clip/pass tag so each
    /// matte's split/alphamerge labels are unique.
    pub fn chain_tagged(effects: &[Effect], canvas: (u32, u32), tag: &str) -> String {
        chain_impl(effects, canvas, false, tag)
    }

    /// Like [`Effect::chain`], but pins every `scale` filter to one thread
    /// (`:threads=1`). Keyed passes run one frame per branch, so thousands of
    /// default-threaded swscale contexts would exhaust the per-user thread
    /// limit before a real clip finishes (ffmpeg's "Failed initializing
    /// scaling graph"). Crops already emit `exact=1` in both forms so an
    /// odd-sized window renders at the pixel size [`Effect::geometry`] tracks
    /// (ffmpeg otherwise floors odd crop sizes to the chroma subsampling).
    pub fn chain_exact(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, true, "fx")
    }

    /// [`Effect::chain_exact`] with a graph-unique `tag`; see
    /// [`Effect::chain_tagged`].
    pub fn chain_exact_tagged(effects: &[Effect], canvas: (u32, u32), tag: &str) -> String {
        chain_impl(effects, canvas, true, tag)
    }

    /// The picture geometry a whole chain leaves on `canvas`: the visible box
    /// and the projection from the source frame's normalized `[0, 1]`
    /// coordinates. This is the same tracker [`Effect::chain`] builds its
    /// filters from, so a check can never drift from the rendered picture.
    ///
    /// Static-chain view: callers that see keyframes resolve [`Effect::at`]
    /// (or [`Effect::resolved_stack`]) at the sampled time first.
    pub fn geometry(effects: &[Effect], canvas: (u32, u32)) -> EffectGeometry {
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture, false).1;
        }
        EffectGeometry { picture }
    }

    /// Does the chain leave any transparent canvas? The monitor composites the
    /// layer below when it does; the export's overlay handles it directly.
    pub fn masks(effects: &[Effect], canvas: (u32, u32)) -> bool {
        // A matte is an alpha mask by definition; composite conservatively.
        if effects
            .iter()
            .any(|effect| matches!(effect, Effect::Matte { .. } | Effect::ImageMatte { .. }))
        {
            return true;
        }
        // A keyed geometry effect may mask the canvas at some key even when
        // its static base is full-frame; composite conservatively then.
        if effects.iter().any(|effect| {
            effect.is_keyed()
                && matches!(
                    effect,
                    Effect::Crop { .. } | Effect::Scale { .. } | Effect::Offset { .. }
                )
        }) {
            return true;
        }
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture, false).1;
        }
        !picture.content.is_full(canvas)
    }

    /// One effect: its filter and the picture box it leaves behind. Computing
    /// both together keeps the emitted geometry and the tracked box from
    /// drifting apart.
    pub(in crate::timeline) fn apply(
        &self,
        canvas: (u32, u32),
        picture: Picture,
        exact: bool,
    ) -> (String, Picture) {
        match self {
            Effect::Crop { x, y, w, h, .. } => {
                if picture.content.is_empty() {
                    return (String::new(), picture); // already invisible
                }
                let next = crop_content(*x, *y, *w, *h, picture.content);
                if next == picture.content {
                    return (String::new(), picture); // no inset: nothing to mask
                }
                let (fw, fh) = canvas;
                let (x, y) = (next.x, next.y);
                (
                    format!(
                        "format=yuva420p,crop={}:{}:{x}:{y}:exact=1,\
                         pad={fw}:{fh}:{x}:{y}:color=black@0",
                        next.w, next.h,
                    ),
                    Picture {
                        content: next,
                        changed: true,
                        ..picture
                    },
                )
            }
            Effect::Scale { w, h, .. } => {
                if picture.content.is_empty() {
                    (String::new(), picture) // already invisible
                } else {
                    scale_content(*w, *h, canvas, picture, exact)
                }
            }
            Effect::Offset { x, y, .. } => offset_content(*x, *y, canvas, picture),
            Effect::Matte {
                x,
                y,
                w,
                h,
                feather,
                ..
            } => {
                let content = picture.content;
                if content.is_empty() {
                    return (String::new(), picture);
                }
                let window = crop_content(*x, *y, *w, *h, content);
                let cx = window.x as f64 + window.w as f64 / 2.0;
                let cy = window.y as f64 + window.h as f64 / 2.0;
                let rx = (window.w as f64 / 2.0).max(0.5);
                let ry = (window.h as f64 / 2.0).max(0.5);
                let (rx2, ry2) = (rx * rx, ry * ry);
                let feather = feather.clamp(0.0, 100.0);
                let mut next = picture;
                next.mask.add_ellipse(EllipseMask { cx, cy, rx, ry });
                let dx = format!("((X-{cx:.6})*(X-{cx:.6}))");
                let dy = format!("((Y-{cy:.6})*(Y-{cy:.6}))");
                let d2 = format!("({dx}/{rx2:.6}+{dy}/{ry2:.6})");
                let alpha = if feather <= 0.0 {
                    format!("if(lte({d2},1),alpha(X,Y),0)")
                } else {
                    let span = feather / 100.0;
                    format!("alpha(X,Y)*clip((1-sqrt({d2}))/{span:.6},0,1)")
                };
                (
                    format!(
                        "format=yuva420p,geq=lum='lum(X,Y)':cb='cb(X,Y)':cr='cr(X,Y)':a='{alpha}'"
                    ),
                    next,
                )
            }
            Effect::ImageMatte { .. } => {
                let mut next = picture;
                next.mask.unmodeled = true;
                (String::new(), next)
            }
            Effect::Eq {
                brightness,
                contrast,
                saturation,
                temperature,
                tint,
                highlights,
                shadows,
                ..
            } => {
                let mut filters: Vec<String> = Vec::new();
                if *temperature != EQ_TEMPERATURE_NEUTRAL {
                    filters.push(format!("colortemperature=temperature={temperature}"));
                }
                filters.push(format!(
                    "eq=brightness={brightness}:contrast={contrast}:saturation={saturation}"
                ));
                if *tint != 0.0 {
                    let green = -*tint;
                    filters.push(format!(
                        "colorbalance=gs={green}:gm={green}:gh={green}:pl=1"
                    ));
                }
                if *highlights != 0.0 || *shadows != 0.0 {
                    filters.push(format!(
                        "colorbalance=rs={shadows}:gs={shadows}:bs={shadows}:\
                         rh={highlights}:gh={highlights}:bh={highlights}"
                    ));
                }
                (filters.join(","), picture)
            }
            Effect::Lut { path, .. } => (
                format!("lut3d=file='{}'", escape_filter_path(path)),
                picture,
            ),
        }
    }
}

/// Make a relative image-matte path local for ffmpeg's URL parser: a first
/// component containing `:` (other than `file:`/`pipe:` or a real `scheme://`)
/// gets `./`, matching `nle-ffmpeg`'s path policy without adding a dependency.
fn local_movie_path(path: &str) -> String {
    let p = std::path::Path::new(path);
    let real_scheme = path.split_once("://").is_some_and(|(scheme, _)| {
        !scheme.is_empty()
            && scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    });
    let local_colon = !real_scheme
        && matches!(
            p.components().next(),
            Some(std::path::Component::Normal(first))
                if {
                    let first = first.to_string_lossy();
                    first.contains(':')
                        && !first.starts_with("file:")
                        && !first.starts_with("pipe:")
                }
        );
    if local_colon {
        format!("./{path}")
    } else {
        path.to_string()
    }
}

/// Escape a file path for a filter option inside a quoted filtergraph value.
///
/// The path crosses two parsers, so it takes two escapes in this order: the
/// option parser reads `\` as an escape (so `\`, `:` and `'` each need one),
/// then the graph parser needs the whole value quoted, where a literal `'` is
/// `'\''`. Escaping the graph level first would let it eat the option-level
/// backslashes.
fn escape_filter_path(path: &str) -> String {
    let mut option = String::with_capacity(path.len() + 4);
    for ch in path.chars() {
        if matches!(ch, '\\' | ':' | '\'') {
            option.push('\\');
        }
        option.push(ch);
    }
    option.replace('\'', r"'\''")
}

/// Shared chain builder: every crop filter emits `:exact=1`; `exact` pins
/// `scale` `threads=1` for keyed passes, and `tag` namespaces labels when an
/// image matte needs a labelled subgraph.
fn chain_impl(effects: &[Effect], canvas: (u32, u32), exact: bool, tag: &str) -> String {
    let mut picture = Picture::full(canvas);
    let mut segments: Vec<String> = Vec::new();
    let mut parts: Vec<String> = Vec::new();
    for (i, effect) in effects.iter().enumerate() {
        if let Effect::ImageMatte {
            path,
            channel,
            invert,
            ..
        } = effect
        {
            if picture.content.is_empty() {
                continue;
            }
            let finalize = |parts: &mut Vec<String>| -> String {
                if parts.is_empty() {
                    "format=yuva420p".to_string()
                } else {
                    let mut chain = std::mem::take(parts).join(",");
                    chain.push_str(",format=yuva420p");
                    chain
                }
            };
            let pre = finalize(&mut parts);
            let pre_label = format!("{tag}_im{i}_pre");
            let raw = format!("{tag}_im{i}_raw");
            let mask = format!("{tag}_im{i}_mask");
            let base = format!("{tag}_im{i}_base");
            let alpha_src = format!("{tag}_im{i}_alpha_src");
            let alpha = format!("{tag}_im{i}_alpha");
            let combined = format!("{tag}_im{i}_combined");
            segments.push(format!("{pre}[{pre_label}]"));
            segments.push(format!(
                "movie=filename='{}'[{raw}]",
                escape_filter_path(&local_movie_path(path))
            ));
            let source = match channel {
                ImageMatteChannel::Luma => "format=gray",
                ImageMatteChannel::Alpha => "format=rgba,alphaextract",
            };
            let invert = if *invert { ",negate" } else { "" };
            let threads = if exact { ":threads=1" } else { "" };
            segments.push(format!(
                "[{raw}]{source},scale={}:{}{threads}{invert},setpts=PTS-STARTPTS[{mask}]",
                canvas.0, canvas.1
            ));
            segments.push(format!("[{pre_label}]split=2[{base}][{alpha_src}]"));
            segments.push(format!("[{alpha_src}]alphaextract[{alpha}]"));
            segments.push(format!(
                "[{alpha}][{mask}]blend=all_mode=multiply[{combined}]"
            ));
            parts = vec![format!("[{base}][{combined}]alphamerge")];
            continue;
        }
        let (filter, next) = effect.apply(canvas, picture, exact);
        if !filter.is_empty() {
            parts.push(filter);
        }
        picture = next;
    }
    if segments.is_empty() {
        return parts.join(",");
    }
    let tail = parts.join(",");
    if !tail.is_empty() {
        segments.push(tail);
    }
    segments.join(";\n")
}
