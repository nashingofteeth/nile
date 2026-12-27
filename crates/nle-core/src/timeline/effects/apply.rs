//! Effect filter chains and the picture tracker: `Effect::chain`,
//! `Effect::chain_exact`, `Effect::geometry`, `Effect::masks` and the
//! per-effect filter builder `Effect::apply` live here so the model file
//! stays within its line budget.
//!
//! The picture box is threaded through every effect so `scale` resizes the
//! current box about its centre, `crop` selects a window inside it, `matte`
//! masks an ellipse inside it, and colour effects leave it alone. Anything
//! outside the box is transparent, so a lower track shows through (black when
//! none does — the classic single-track graph drops alpha at the end).

use super::super::geometry::{
    EffectGeometry, Picture, crop_content, offset_content, scale_content,
};
use super::super::keyframe::EQ_TEMPERATURE_NEUTRAL;
use super::Effect;

impl Effect {
    /// The ffmpeg filters for a whole chain, comma-joined (empty when nothing
    /// renders). The picture box is threaded through: `scale` resizes the
    /// current box about its centre, `crop` selects a window inside it, and colour
    /// effects leave it alone. Anything outside the box is transparent, so a
    /// lower track shows through (black when none does — the classic
    /// single-track graph drops alpha at the end).
    pub fn chain(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, false)
    }

    /// Like [`Effect::chain`], but marks every `crop` filter `exact=1` so an
    /// odd-sized window renders at the pixel size `Effect::geometry` tracks
    /// (ffmpeg otherwise floors odd crop sizes to the chroma subsampling).
    /// Used by the keyed stack passes; the static chain stays byte-identical.
    pub fn chain_exact(effects: &[Effect], canvas: (u32, u32)) -> String {
        chain_impl(effects, canvas, true)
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
            .any(|effect| matches!(effect, Effect::Matte { .. }))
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
                        "format=yuva420p,crop={}:{}:{x}:{y}{exact},\
                         pad={fw}:{fh}:{x}:{y}:color=black@0",
                        next.w,
                        next.h,
                        exact = if exact { ":exact=1" } else { "" },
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
            Effect::Offset { x, y, .. } => offset_content(*x, *y, canvas, picture, exact),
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
                let rx2 = (window.w as f64 / 2.0).max(0.5).powi(2);
                let ry2 = (window.h as f64 / 2.0).max(0.5).powi(2);
                let feather = feather.clamp(0.0, 100.0);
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
                    picture,
                )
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
            // The path crosses two parsers, so it takes two escapes in this
            // order: the option parser reads `\` as an escape (so `\`, `:` and
            // `'` each need one), then the graph parser needs the whole value
            // quoted, where a literal `'` is `'\''`. Escaping the graph level
            // first would let it eat the option-level backslashes.
            Effect::Lut { path, .. } => {
                let mut option = String::with_capacity(path.len() + 4);
                for ch in path.chars() {
                    if matches!(ch, '\\' | ':' | '\'') {
                        option.push('\\');
                    }
                    option.push(ch);
                }
                let quoted = option.replace('\'', r"'\''");
                (format!("lut3d=file='{quoted}'"), picture)
            }
        }
    }
}

/// Shared chain builder: `exact` adds `:exact=1` to every crop filter.
fn chain_impl(effects: &[Effect], canvas: (u32, u32), exact: bool) -> String {
    let mut picture = Picture::full(canvas);
    let mut parts: Vec<String> = Vec::new();
    for effect in effects {
        let (filter, next) = effect.apply(canvas, picture, exact);
        if !filter.is_empty() {
            parts.push(filter);
        }
        picture = next;
    }
    parts.join(",")
}
