//! Per-clip video effects: the typed chain, its geometry tracker, and the
//! crop keyframe list.

use serde::{Deserialize, Serialize};

use crate::time::{Seconds, rational_ser};

use super::MAX_TIMELINE_SECONDS;

/// How a crop key's move is shaped between the previous key (or the static
/// base) and this key.
///
/// The ease belongs to the **destination** key: it shapes the move *ending* at
/// that key. The head ramp (static base to the first key) therefore uses the
/// first key's ease.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Ease {
    /// Constant speed: the historical exact-rational ramp.
    #[default]
    Linear,
    /// Smoothstep: `t*t*(3-2t)`, with a zero-slope start and end.
    Smoothstep,
}

impl Ease {
    /// Is this the linear (historical, exact-rational) ramp?
    pub fn is_linear(&self) -> bool {
        matches!(self, Ease::Linear)
    }

    /// The ratio of the ramp's peak speed to its average (`|x1-x0|/span`).
    /// Smoothstep peaks at `1.5` in the middle; a check that bounds the
    /// average rate must multiply by this, or a fast eased pan passes.
    pub fn peak_rate_factor(self) -> f64 {
        match self {
            Ease::Linear => 1.0,
            Ease::Smoothstep => 1.5,
        }
    }
}

/// One crop-window keyframe. `at` is clip-relative timeline seconds (after
/// speed); x/y/w/h use the same percentages as the static window. A key's
/// [`ease`](CropKey::ease) shapes the move ending at it, so the head ramp uses
/// the first key's ease.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CropKey {
    /// Clip-relative timeline time of the key (after speed), in seconds.
    #[serde(with = "rational_ser")]
    pub at: Seconds,
    /// Crop window x, as a percentage of the source width.
    pub x: f64,
    /// Crop window y, as a percentage of the source height.
    pub y: f64,
    /// Crop window width, as a percentage of the source width.
    pub w: f64,
    /// Crop window height, as a percentage of the source height.
    pub h: f64,
    /// Ease shaping the move ending at this key. Defaults to linear.
    #[serde(default, skip_serializing_if = "Ease::is_linear")]
    pub ease: Ease,
}

/// Closed height rungs for authoring keyframes. This is deliberately only a
/// front-end restriction: removing the list later accepts any valid height
/// without a schema change.
pub const CROP_RUNGS: &[f64] = &[20.0, 25.0, 33.0, 40.0, 50.0, 60.0, 66.0, 75.0, 80.0, 100.0];

/// Serde default for a crop origin that predates the field.
fn zero_seconds() -> Seconds {
    Seconds::from_integer(0)
}

/// Skip a zero origin in saved files; the derived `Default` equivalent keeps
/// hand-written and old projects readable.
fn is_zero_seconds(value: &Seconds) -> bool {
    *value == Seconds::from_integer(0)
}

impl CropKey {
    /// The nearest allowed height that still fits below `y`, for an
    /// authoring path. `None` when no rung fits.
    pub fn snapped_h(&self) -> Option<f64> {
        CROP_RUNGS
            .iter()
            .copied()
            .filter(|rung| *rung <= 100.0 - self.y)
            .min_by(|a, b| (a - self.h).abs().total_cmp(&(b - self.h).abs()))
    }
}

/// A per-clip video effect, applied in export after the retime and before
/// the geometry normalize. Typed (not raw ffmpeg fragments) so it stays
/// serializable and safe to hand to the graph.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[rustfmt::skip] pub enum Effect {
    /// A crop window, as percentages of the picture at this point in the
    /// chain: `x`/`y` are the top-left corner, `w`/`h` the window size. The kept picture stays where
    /// it is; the surrounding strips become transparent, so an upper track
    /// shows through them (black when nothing is below).
    Crop {
        /// Crop window x, as a percentage of the source width.
        x: f64,
        /// Crop window y, as a percentage of the source height.
        y: f64,
        /// Crop window width, as a percentage of the source width.
        w: f64,
        /// Crop window height, as a percentage of the source height.
        h: f64,
        /// Keyframes at authored clip-relative timeline seconds. Empty means
        /// a static window using the fields above.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        keys: Vec<CropKey>,
        /// Authored-line origin relative to the clip's visible head. A split
        /// or trim-in advances it instead of rewriting the keys, so both
        /// halves keep the same authored ramp; sampling and rendering use
        /// `local time + origin`.
        #[serde(
            default = "zero_seconds",
            skip_serializing_if = "is_zero_seconds",
            with = "rational_ser::signed"
        )]
        origin: Seconds,
    },
    /// `scale`, as percentages of the picture at this point in the chain
    /// (100 = unchanged). Below 100% it shrinks about its centre and pads
    /// transparently, so a lower track shows through; above 100% is a zoom.
    Scale { /** Width, as a percentage of the current picture width. */ w: f64, /** Height, as a percentage of the current picture height. */ h: f64 },
    /// `offset`, as percentages of the distance from the picture's current
    /// position to the edge: `x` moves right (negative left), `y` moves down
    /// (negative up). 0 is no move and ±100 puts it fully off-screen; the
    /// vacated area is transparent, so a lower track shows through.
    Offset { /** Horizontal move, as a percentage of the distance to the edge. */ x: f64, /** Vertical move, as a percentage of the distance to the edge. */ y: f64 },
    /// `eq=brightness=…:contrast=…:saturation=…`.
    Eq {
        /// Brightness as an ffmpeg `eq` fraction: −1..1, neutral 0.
        brightness: f64,
        /// Contrast as an ffmpeg `eq` fraction: neutral 1.
        contrast: f64,
        /// Saturation as an ffmpeg `eq` fraction: neutral 1.
        saturation: f64,
    },
    /// `lut3d=file=…`.
    Lut { /** Path to the 3D LUT file. */ path: String },
}

impl Effect {
    /// The short name used by notices, `nile show`, and the effects panel.
    pub fn kind(&self) -> &'static str {
        match self {
            Effect::Crop { .. } => "crop",
            Effect::Scale { .. } => "scale",
            Effect::Offset { .. } => "offset",
            Effect::Eq { .. } => "eq",
            Effect::Lut { .. } => "lut",
        }
    }

    /// Does this effect carry crop keyframes?
    pub fn is_keyed_crop(&self) -> bool {
        matches!(
            self,
            Effect::Crop { keys, .. } if !keys.is_empty()
        )
    }

    /// Why this effect cannot be persisted, or `None` when it is valid.
    ///
    /// Refuses non-finite parameters and values outside the model's bounds:
    /// a crop window/key/origin, scale percentages, offset travel, and the
    /// `eq` fractions. The renderer clamps/saturates some of these, but the
    /// authoring paths cannot produce them; a hand-edited project must not
    /// load a state the UI cannot create.
    pub fn validation_error(&self) -> Option<&'static str> {
        if !self.is_finite() {
            return Some("effect parameter is non-finite");
        }
        match self {
            Effect::Crop {
                x,
                y,
                w,
                h,
                keys,
                origin,
            } => {
                let bad = |x: f64, y: f64, w: f64, h: f64| {
                    x < 0.0 || y < 0.0 || w <= 0.0 || h <= 0.0 || x + w > 100.0 || y + h > 100.0
                };
                let limit = Seconds::from_integer(MAX_TIMELINE_SECONDS);
                if bad(*x, *y, *w, *h)
                    || keys.iter().any(|key| bad(key.x, key.y, key.w, key.h))
                    || keys.iter().any(|key| key.at < Seconds::from_integer(0))
                    || keys.windows(2).any(|pair| pair[0].at >= pair[1].at)
                    || *origin < -limit
                    || *origin > limit
                {
                    Some("effect parameter is out of range")
                } else {
                    None
                }
            }
            Effect::Scale { w, h } => {
                if !(1.0..=1000.0).contains(w) || !(1.0..=1000.0).contains(h) {
                    Some("scale width/height must be 1..=1000")
                } else {
                    None
                }
            }
            Effect::Offset { x, y } => {
                if !(-100.0..=100.0).contains(x) || !(-100.0..=100.0).contains(y) {
                    Some("offset x/y must be -100..=100")
                } else {
                    None
                }
            }
            Effect::Eq {
                brightness,
                contrast,
                saturation,
            } => {
                if !(-1.0..=1.0).contains(brightness) {
                    Some("eq brightness must be -1..=1")
                } else if !(-1000.0..=1000.0).contains(contrast) {
                    Some("eq contrast must be -1000..=1000")
                } else if !(0.0..=3.0).contains(saturation) {
                    Some("eq saturation must be 0..=3")
                } else {
                    None
                }
            }
            Effect::Lut { .. } => None,
        }
    }

    /// Whether [`Effect::validation_error`] reports no problem: every numeric
    /// parameter is finite and inside its model bounds.
    pub fn is_valid(&self) -> bool {
        self.validation_error().is_none()
    }

    /// Every numeric parameter is finite.
    pub fn is_finite(&self) -> bool {
        match self {
            Effect::Crop {
                x, y, w, h, keys, ..
            } => {
                [x, y, w, h].iter().all(|v| v.is_finite())
                    && keys
                        .iter()
                        .all(|key| [key.x, key.y, key.w, key.h].iter().all(|v| v.is_finite()))
            }
            Effect::Scale { w, h } => w.is_finite() && h.is_finite(),
            Effect::Offset { x, y } => x.is_finite() && y.is_finite(),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
            } => brightness.is_finite() && contrast.is_finite() && saturation.is_finite(),
            Effect::Lut { .. } => true,
        }
    }

    /// The parameters as one line — the panel's detail column.
    pub fn details(&self) -> String {
        match self {
            Effect::Crop {
                x, y, w, h, keys, ..
            } if !keys.is_empty() => {
                format!("{w}×{h} @ {x},{y} · {} key(s)", keys.len())
            }
            Effect::Crop { x, y, w, h, .. } => format!("{w}×{h} @ {x},{y}"),
            Effect::Scale { w, h } => format!("{w}% × {h}%"),
            Effect::Offset { x, y } => format!("x {x}% · y {y}%"),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
            } => format!("b {brightness} · c {contrast} · s {saturation}"),
            // The full path is noise in a one-line row; the file name is the
            // part that identifies the LUT.
            Effect::Lut { path } => std::path::Path::new(path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
        }
    }

    /// The ffmpeg filters for a whole chain, comma-joined (empty when nothing
    /// renders). The picture box is threaded through: `scale` resizes the
    /// current box about its centre, `crop` selects a window inside it, and colour
    /// effects leave it alone. Anything outside the box is transparent, so a
    /// lower track shows through (black when none does — the classic
    /// single-track graph drops alpha at the end).
    pub fn chain(effects: &[Effect], canvas: (u32, u32)) -> String {
        let mut picture = Picture::full(canvas);
        let mut parts: Vec<String> = Vec::new();
        for effect in effects {
            let (filter, next) = effect.apply(canvas, picture);
            if !filter.is_empty() {
                parts.push(filter);
            }
            picture = next;
        }
        parts.join(",")
    }

    /// The picture geometry a whole chain leaves on `canvas`: the visible box
    /// and the projection from the source frame's normalized `[0, 1]`
    /// coordinates. This is the same tracker [`Effect::chain`] builds its
    /// filters from, so a check can never drift from the rendered picture.
    ///
    /// A keyed crop renders through its own pass graph: the exporter's
    /// `effect_chain` refuses it, and this models the static chain only (the
    /// crop's static fields). Callers that see keyframes must use the keyed
    /// window at the sampled time, not this result.
    pub fn geometry(effects: &[Effect], canvas: (u32, u32)) -> EffectGeometry {
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture).1;
        }
        EffectGeometry { picture }
    }

    /// Does the chain leave any transparent canvas? The monitor composites the
    /// layer below when it does; the export's overlay handles it directly.
    pub fn masks(effects: &[Effect], canvas: (u32, u32)) -> bool {
        if effects.iter().any(|effect| {
            matches!(
                effect,
                Effect::Crop { keys, .. }
                    if keys.iter().any(|key| {
                        key.x != 0.0 || key.y != 0.0 || key.w != 100.0 || key.h != 100.0
                    })
            )
        }) {
            return true;
        }
        let mut picture = Picture::full(canvas);
        for effect in effects {
            picture = effect.apply(canvas, picture).1;
        }
        !picture.content.is_full(canvas)
    }

    /// One effect: its filter and the picture box it leaves behind. Computing
    /// both together keeps the emitted geometry and the tracked box from
    /// drifting apart.
    fn apply(&self, canvas: (u32, u32), picture: Picture) -> (String, Picture) {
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
                        "format=yuva420p,crop={}:{}:{x}:{y},\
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
            Effect::Scale { w, h } => {
                if picture.content.is_empty() {
                    (String::new(), picture) // already invisible
                } else {
                    scale_content(*w, *h, canvas, picture)
                }
            }
            Effect::Offset { x, y } => offset_content(*x, *y, canvas, picture),
            Effect::Eq {
                brightness,
                contrast,
                saturation,
            } => (
                format!("eq=brightness={brightness}:contrast={contrast}:saturation={saturation}"),
                picture,
            ),
            // The path crosses two parsers, so it takes two escapes in this
            // order: the option parser reads `\` as an escape (so `\`, `:` and
            // `'` each need one), then the graph parser needs the whole value
            // quoted, where a literal `'` is `'\''`. Escaping the graph level
            // first would let it eat the option-level backslashes.
            Effect::Lut { path } => {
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

/// The visible picture and its source projection after an effect chain; see
/// [`Effect::geometry`]. Rectangle positions are canvas pixels, and projection
/// inputs are fractions of the source frame (`0.0..=1.0`). The source frame is
/// the same size as the canvas: effects run before the output normalize scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectGeometry {
    picture: Picture,
}

impl EffectGeometry {
    /// The visible picture box on the canvas: `(x, y, w, h)` in pixels.
    pub fn visible(&self) -> (i64, i64, i64, i64) {
        let content = self.picture.content;
        (content.x, content.y, content.w, content.h)
    }

    /// No picture pixels reach the canvas; the layer is fully transparent.
    pub fn is_empty(&self) -> bool {
        self.picture.content.is_empty()
    }

    /// Did a geometry effect actually rewrite the picture? A no-op scale or a
    /// full-window crop leaves the frame untouched, exactly like no effect.
    pub fn changes_picture(&self) -> bool {
        self.picture.changed
    }

    /// Map a source-frame rectangle (fractions, `0.0..=1.0`) to canvas pixels:
    /// `(x, y, w, h)`.
    pub fn project(&self, x: f64, y: f64, w: f64, h: f64) -> (f64, f64, f64, f64) {
        let map = self.picture.map;
        let x0 = map.scale_x * x + map.offset_x;
        let y0 = map.scale_y * y + map.offset_y;
        let x1 = map.scale_x * (x + w) + map.offset_x;
        let y1 = map.scale_y * (y + h) + map.offset_y;
        (x0, y0, x1 - x0, y1 - y0)
    }
}

/// The chain's source-frame → canvas projection, per axis:
/// `canvas = scale × source + offset`. `source` is a normalized `[0, 1]`
/// coordinate, so the identity over a `W`-wide canvas has `scale = W`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Map {
    scale_x: f64,
    offset_x: f64,
    scale_y: f64,
    offset_y: f64,
}

impl Map {
    fn full((w, h): (u32, u32)) -> Self {
        Self {
            scale_x: f64::from(w),
            offset_x: 0.0,
            scale_y: f64::from(h),
            offset_y: 0.0,
        }
    }
}

/// The chain's working state: the visible box and the projection that put it
/// there. `changed` separates a no-op chain (full frame, identity projection)
/// from a zoom that was clipped back to the full canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Picture {
    content: Content,
    map: Map,
    changed: bool,
}

impl Picture {
    fn full(canvas: (u32, u32)) -> Self {
        Self {
            content: Content::full(canvas),
            map: Map::full(canvas),
            changed: false,
        }
    }
}

/// The visible picture inside the effect canvas, in canvas pixels. `x`/`y`
/// are non-negative and the box is clipped to the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Content {
    x: i64,
    y: i64,
    w: i64,
    h: i64,
}

impl Content {
    fn full((w, h): (u32, u32)) -> Self {
        Self {
            x: 0,
            y: 0,
            w: i64::from(w),
            h: i64::from(h),
        }
    }

    /// No picture left on the canvas: the frame is fully transparent.
    fn empty() -> Self {
        Self {
            x: 0,
            y: 0,
            w: 0,
            h: 0,
        }
    }

    fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    fn is_full(&self, canvas: (u32, u32)) -> bool {
        *self == Self::full(canvas)
    }
}

/// A frame that is entirely transparent black. Used when a geometry effect
/// leaves nothing on the canvas (e.g. offset 100%). Zeroing RGB as well as
/// alpha matters: the single-track export drops alpha to black.
fn transparent_filter() -> String {
    "format=yuva420p,colorchannelmixer=rr=0:gg=0:bb=0:aa=0".to_string()
}

/// A window inside `content`: `x`/`y` are percentages from its top-left and
/// `w`/`h` percentages of its size. Clamped so a hand-edited project cannot
/// crop past the picture.
fn crop_content(x: f64, y: f64, w: f64, h: f64, content: Content) -> Content {
    if content.is_empty() {
        return content;
    }
    let pct = |size: i64, value: f64| {
        ((size as f64 * value / 100.0).round() as i64).clamp(0, size.max(0))
    };
    let left = pct(content.w, x).min(content.w);
    let top = pct(content.h, y).min(content.h);
    let width = pct(content.w, w).clamp(2, content.w.max(2));
    let height = pct(content.h, h).clamp(2, content.h.max(2));
    let w = width.min((content.w - left).max(2));
    let h = height.min((content.h - top).max(2));
    let l = left;
    let t = top;
    Content {
        x: content.x + l.min((content.w - w).max(0)),
        y: content.y + t.min((content.h - h).max(0)),
        w,
        h,
    }
}

/// Resize the current box to `w`/`h` percent of itself, about its centre. The
/// scaled picture is clipped to the canvas and padded transparently around it,
/// so a lower track shows through; above 100% it is a centre zoom.
fn scale_content(wpct: f64, hpct: f64, canvas: (u32, u32), picture: Picture) -> (String, Picture) {
    let content = picture.content;
    if content.is_empty() {
        return (String::new(), picture);
    }
    let (fw, fh) = (i64::from(canvas.0), i64::from(canvas.1));
    let size = |base: i64, pct: f64| {
        ((base as f64 * pct / 100.0).round() as i64).clamp(2, i64::from(u32::MAX / 4))
    };
    let (sw, sh) = (size(content.w, wpct), size(content.h, hpct));
    // Keep the box's centre (doubled, so an odd size stays integral).
    let sx = (2 * content.x + content.w - sw) / 2;
    let sy = (2 * content.y + content.h - sh) / 2;
    // Clip the scaled picture to the canvas.
    let ix = sx.max(0);
    let iy = sy.max(0);
    let w = (sx + sw).min(fw) - ix;
    let h = (sy + sh).min(fh) - iy;
    if w < 2 || h < 2 {
        return (
            transparent_filter(),
            Picture {
                content: Content::empty(),
                changed: true,
                ..picture
            },
        );
    }
    let next = Content {
        x: ix.min(fw - w),
        y: iy.min(fh - h),
        w,
        h,
    };
    // 100% (or a rounding no-op) renders nothing.
    if sw == content.w && sh == content.h && next == content {
        return (String::new(), picture);
    }
    // Extend the projection by the same resize: the scaled box starts at
    // `sx`, and a source point already on the canvas moves with it.
    let kx = sw as f64 / content.w as f64;
    let ky = sh as f64 / content.h as f64;
    let map = Map {
        scale_x: picture.map.scale_x * kx,
        offset_x: sx as f64 + (picture.map.offset_x - content.x as f64) * kx,
        scale_y: picture.map.scale_y * ky,
        offset_y: sy as f64 + (picture.map.offset_y - content.y as f64) * ky,
    };
    let mut chain = String::from("format=yuva420p");
    if !content.is_full(canvas) {
        chain += &format!(
            ",crop={}:{}:{}:{}",
            content.w, content.h, content.x, content.y
        );
    }
    chain += &format!(",scale={sw}:{sh}");
    // The scaled picture can stick out of the canvas: crop the overflow.
    if next.x != sx || next.y != sy || next.w != sw || next.h != sh {
        chain += &format!(
            ",crop={}:{}:{}:{}",
            next.w,
            next.h,
            next.x - sx,
            next.y - sy
        );
    }
    if !next.is_full(canvas) {
        chain += &format!(",pad={fw}:{fh}:{}:{}:color=black@0", next.x, next.y);
    }
    (
        chain,
        Picture {
            content: next,
            map,
            changed: true,
        },
    )
}

/// Move the current box toward an edge by `x`/`y` percent of the distance to
/// it. 0 is no move, ±100 puts the picture fully off-canvas (a transparent
/// frame); intermediate values leave the rest of the picture on screen.
fn offset_content(xpct: f64, ypct: f64, canvas: (u32, u32), picture: Picture) -> (String, Picture) {
    let content = picture.content;
    if content.is_empty() {
        return (String::new(), picture);
    }
    let (fw, fh) = (i64::from(canvas.0), i64::from(canvas.1));
    // Right/up use the room to that edge; left/down use the room to the
    // other one, so ±100 always reaches the edge from where the picture is.
    let dx = if xpct >= 0.0 {
        ((fw - content.x) as f64 * xpct / 100.0).round() as i64
    } else {
        -(((content.x + content.w) as f64) * -xpct / 100.0).round() as i64
    };
    let dy = if ypct >= 0.0 {
        ((fh - content.y) as f64 * ypct / 100.0).round() as i64
    } else {
        -(((content.y + content.h) as f64) * -ypct / 100.0).round() as i64
    };
    if dx == 0 && dy == 0 {
        return (String::new(), picture);
    }
    // The casts saturate (a hand-edited `1e300` percent becomes
    // `i64::MAX`), so the i64 adds must not assume the add stays in range:
    // `x + i64::MAX` overflow-panicked the debug build and wrapped into
    // garbage crop/pad coordinates in release. Saturate instead — the
    // result is "the picture moved to or past the edge", which is what a
    // huge percentage means.
    let nx = content.x.saturating_add(dx);
    let ny = content.y.saturating_add(dy);
    // The part of the moved picture still on the canvas.
    let ix = nx.max(0);
    let iy = ny.max(0);
    let vw = nx.saturating_add(content.w).min(fw).saturating_sub(ix);
    let vh = ny.saturating_add(content.h).min(fh).saturating_sub(iy);
    if vw < 2 || vh < 2 {
        // Fully (or within a pixel) off canvas: a transparent layer. At
        // ±100% of the canvas the picture is entirely outside.
        return (
            transparent_filter(),
            Picture {
                content: Content::empty(),
                changed: true,
                ..picture
            },
        );
    }
    // Source offset inside the picture and destination on the canvas.
    let sx = ix.saturating_sub(nx);
    let sy = iy.saturating_sub(ny);
    let next = Content {
        x: ix,
        y: iy,
        w: vw,
        h: vh,
    };
    let map = Map {
        offset_x: picture.map.offset_x + dx as f64,
        offset_y: picture.map.offset_y + dy as f64,
        ..picture.map
    };
    let mut chain = String::from("format=yuva420p");
    if !content.is_full(canvas) {
        chain += &format!(
            ",crop={}:{}:{}:{}",
            content.w, content.h, content.x, content.y
        );
    }
    if vw != content.w || vh != content.h {
        chain += &format!(",crop={vw}:{vh}:{sx}:{sy}");
    }
    chain += &format!(",pad={fw}:{fh}:{}:{}:color=black@0", next.x, next.y);
    (
        chain,
        Picture {
            content: next,
            map,
            changed: true,
        },
    )
}
