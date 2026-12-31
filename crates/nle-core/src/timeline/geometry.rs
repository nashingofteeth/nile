//! The effect chain's geometry tracker: the visible box and source projection
//! shared by the static chain, checks and the monitor.

use crate::project::Fit;

/// One elliptical alpha matte in the tracker's canvas pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct EllipseMask {
    pub(super) cx: f64,
    pub(super) cy: f64,
    pub(super) rx: f64,
    pub(super) ry: f64,
}

/// Alpha coverage tracked alongside the opaque picture box. A second ellipse
/// or an image matte cannot be represented by one analytic ellipse and marks
/// the geometry unmodeled so CV checks answer unverifiable instead of guessing.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub(super) struct MaskState {
    pub(super) ellipse: Option<EllipseMask>,
    pub(super) unmodeled: bool,
}

impl MaskState {
    pub(super) fn add_ellipse(&mut self, mask: EllipseMask) {
        if self.ellipse.is_none() {
            self.ellipse = Some(mask);
        } else {
            self.unmodeled = true;
        }
    }

    fn scaled(self, content: Content, sx: i64, sy: i64, kx: f64, ky: f64) -> Self {
        let ellipse = self.ellipse.map(|e| EllipseMask {
            cx: sx as f64 + (e.cx - content.x as f64) * kx,
            cy: sy as f64 + (e.cy - content.y as f64) * ky,
            rx: e.rx * kx,
            ry: e.ry * ky,
        });
        Self { ellipse, ..self }
    }

    fn offset(self, dx: i64, dy: i64) -> Self {
        let ellipse = self.ellipse.map(|e| EllipseMask {
            cx: e.cx + dx as f64,
            cy: e.cy + dy as f64,
            ..e
        });
        Self { ellipse, ..self }
    }
}

/// The visible picture and its source projection after an effect chain; see
/// `Effect::geometry`. Rectangle positions are canvas pixels, and projection
/// inputs are fractions of the source frame (`0.0..=1.0`). The source frame is
/// the same size as the canvas: effects run before the output normalize scale.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EffectGeometry {
    pub(super) picture: Picture,
}

impl EffectGeometry {
    /// Resolve `effects` on a `scale`× supersampled canvas (keyed deliverables
    /// use 2×); `*_scaled` accessors read the result back in source pixels.
    pub(crate) fn scaled(effects: &[super::Effect], canvas: (u32, u32), scale: u32) -> Self {
        let scale = scale.max(1);
        if scale == 1 {
            return super::Effect::geometry(effects, canvas);
        }
        let scaled = (
            canvas.0.saturating_mul(scale),
            canvas.1.saturating_mul(scale),
        );
        let mut picture = Picture::full(scaled);
        for effect in effects {
            picture = effect.apply(scaled, picture, false).1;
        }
        Self { picture }
    }
    /// Map a source-space geometry (resolved on a `scale`× supersampled
    /// source canvas) through the sequence fit onto the output `canvas`.
    /// The box and matte ellipse land in output pixels, and the projection
    /// maps normalized source coordinates to output pixels, so adjustment
    /// layers can compose on the composite like export.
    pub(crate) fn fitted(
        self,
        source: (u32, u32),
        fit: Fit,
        canvas: (u32, u32),
        scale: u32,
    ) -> Self {
        let compress = f64::from(scale.max(1));
        let (sw, sh) = (f64::from(source.0), f64::from(source.1));
        let (cw, ch) = (f64::from(canvas.0), f64::from(canvas.1));
        if sw <= 0.0 || sh <= 0.0 || cw <= 0.0 || ch <= 0.0 {
            return Self {
                picture: Picture {
                    content: Content::empty(),
                    changed: true,
                    ..self.picture
                },
            };
        }
        let (sx, sy, ox, oy) = match fit {
            Fit::Stretch => (cw / sw, ch / sh, 0.0, 0.0),
            Fit::Contain => {
                let s = (cw / sw).min(ch / sh);
                (s, s, (cw - sw * s) / 2.0, (ch - sh * s) / 2.0)
            }
            Fit::Cover => {
                let s = (cw / sw).max(ch / sh);
                (s, s, -(sw * s - cw) / 2.0, -(sh * s - ch) / 2.0)
            }
        };
        let content = self.picture.content;
        let x0 = (ox + content.x as f64 / compress * sx).round() as i64;
        let y0 = (oy + content.y as f64 / compress * sy).round() as i64;
        let x1 = (ox + (content.x + content.w) as f64 / compress * sx).round() as i64;
        let y1 = (oy + (content.y + content.h) as f64 / compress * sy).round() as i64;
        let left = x0.clamp(0, i64::from(canvas.0));
        let top = y0.clamp(0, i64::from(canvas.1));
        let right = x1.clamp(0, i64::from(canvas.0)).max(left);
        let bottom = y1.clamp(0, i64::from(canvas.1)).max(top);
        let (w, h) = (right - left, bottom - top);
        let content = if w == 0 || h == 0 {
            Content::empty()
        } else {
            Content {
                x: left,
                y: top,
                w,
                h,
            }
        };
        let map = Map {
            scale_x: self.picture.map.scale_x / compress * sx,
            offset_x: ox + self.picture.map.offset_x / compress * sx,
            scale_y: self.picture.map.scale_y / compress * sy,
            offset_y: oy + self.picture.map.offset_y / compress * sy,
        };
        let mask = MaskState {
            ellipse: self.picture.mask.ellipse.map(|e| EllipseMask {
                cx: ox + e.cx / compress * sx,
                cy: oy + e.cy / compress * sy,
                rx: e.rx / compress * sx,
                ry: e.ry / compress * sy,
            }),
            unmodeled: self.picture.mask.unmodeled,
        };
        Self {
            picture: Picture {
                content,
                map,
                changed: self.picture.changed,
                mask,
            },
        }
    }

    /// Compose this picture with an active adjustment layer's geometry.
    /// `adjustment` is the picture tracker run from `Picture::full(canvas)`
    /// through the adjustment's resolved chain (the export's adjustment
    /// operator), so its crop/scale/offset/matte act relative to the full
    /// output canvas rather than this clip's content box. The clip box and
    /// mask are mapped through the adjustment and intersected with the
    /// region the adjustment leaves visible.
    pub(crate) fn adjusted(self, adjustment: Self, canvas: (u32, u32)) -> Self {
        let cw = f64::from(canvas.0);
        let ch = f64::from(canvas.1);
        let base = self.picture;
        let adj = adjustment.picture;
        let changed = base.changed || adj.changed;
        if cw <= 0.0 || ch <= 0.0 || base.content.is_empty() || adj.content.is_empty() {
            return Self {
                picture: Picture {
                    content: Content::empty(),
                    changed,
                    ..base
                },
            };
        }
        let kx = adj.map.scale_x / cw;
        let ky = adj.map.scale_y / ch;
        let tx = |x: f64| adj.map.scale_x * (x / cw) + adj.map.offset_x;
        let ty = |y: f64| adj.map.scale_y * (y / ch) + adj.map.offset_y;
        let content = base.content;
        let x0 = tx(content.x as f64).round() as i64;
        let x1 = tx((content.x + content.w) as f64).round() as i64;
        let y0 = ty(content.y as f64).round() as i64;
        let y1 = ty((content.y + content.h) as f64).round() as i64;
        let keep = adj.content;
        let left = x0.max(keep.x).max(0);
        let top = y0.max(keep.y).max(0);
        let right = x1.min(keep.x + keep.w).min(i64::from(canvas.0)).max(left);
        let bottom = y1.min(keep.y + keep.h).min(i64::from(canvas.1)).max(top);
        let (w, h) = (right - left, bottom - top);
        let content = if w == 0 || h == 0 {
            Content::empty()
        } else {
            Content {
                x: left,
                y: top,
                w,
                h,
            }
        };
        let map = Map {
            scale_x: base.map.scale_x * kx,
            offset_x: base.map.offset_x * kx + adj.map.offset_x,
            scale_y: base.map.scale_y * ky,
            offset_y: base.map.offset_y * ky + adj.map.offset_y,
        };
        let mut mask = MaskState {
            ellipse: base.mask.ellipse.map(|e| EllipseMask {
                cx: tx(e.cx),
                cy: ty(e.cy),
                rx: e.rx * kx,
                ry: e.ry * ky,
            }),
            unmodeled: base.mask.unmodeled,
        };
        if adj.mask.unmodeled {
            mask.unmodeled = true;
        }
        if let Some(ellipse) = adj.mask.ellipse {
            if mask.ellipse.is_some() {
                mask.unmodeled = true;
            } else {
                mask.ellipse = Some(ellipse);
            }
        }
        Self {
            picture: Picture {
                content,
                map,
                changed,
                mask,
            },
        }
    }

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

    /// Does the stack carry an alpha matte (or an unmodeled image matte)?
    pub(crate) fn has_mask(&self) -> bool {
        self.picture.mask.ellipse.is_some() || self.picture.mask.unmodeled
    }

    /// Does the stack carry alpha coverage the analytic tracker cannot express
    /// (image matte or multiple ellipses)?
    pub(crate) fn has_unmodeled_mask(&self) -> bool {
        self.picture.mask.unmodeled
    }

    /// The tracked elliptical matte in source pixels (canvas / supersample
    /// `scale`), as `(cx, cy, rx, ry)`.
    pub(crate) fn ellipse_scaled(&self, scale: u32) -> Option<(f64, f64, f64, f64)> {
        self.picture.mask.ellipse.map(|e| {
            let s = f64::from(scale.max(1));
            (e.cx / s, e.cy / s, e.rx / s, e.ry / s)
        })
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

    /// The visible box in source pixels for a chain resolved on a `scale`×
    /// supersampled canvas (the keyed export passes use 2×). Coordinates may
    /// be fractional source pixels.
    pub(crate) fn visible_scaled(&self, scale: u32) -> (f64, f64, f64, f64) {
        let (x, y, w, h) = self.visible();
        let s = f64::from(scale.max(1));
        (x as f64 / s, y as f64 / s, w as f64 / s, h as f64 / s)
    }

    /// [`Self::project`] for a chain resolved on a `scale`× supersampled
    /// canvas, returned in source-pixel units.
    pub(crate) fn project_scaled(
        &self,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        scale: u32,
    ) -> (f64, f64, f64, f64) {
        let (x, y, w, h) = self.project(x, y, w, h);
        let s = f64::from(scale.max(1));
        (x / s, y / s, w / s, h / s)
    }
}

/// The chain's source-frame → canvas projection, per axis:
/// `canvas = scale × source + offset`. `source` is a normalized `[0, 1]`
/// coordinate, so the identity over a `W`-wide canvas has `scale = W`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Map {
    scale_x: f64,
    offset_x: f64,
    scale_y: f64,
    offset_y: f64,
}

impl Map {
    pub(super) fn full((w, h): (u32, u32)) -> Self {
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
pub(super) struct Picture {
    pub(super) content: Content,
    pub(super) map: Map,
    pub(super) changed: bool,
    pub(super) mask: MaskState,
}

impl Picture {
    pub(super) fn full(canvas: (u32, u32)) -> Self {
        Self {
            content: Content::full(canvas),
            map: Map::full(canvas),
            changed: false,
            mask: MaskState::default(),
        }
    }
}

/// The visible picture inside the effect canvas, in canvas pixels. `x`/`y`
/// are non-negative and the box is clipped to the canvas.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Content {
    pub(super) x: i64,
    pub(super) y: i64,
    pub(super) w: i64,
    pub(super) h: i64,
}

impl Content {
    pub(super) fn full((w, h): (u32, u32)) -> Self {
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

    pub(super) fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub(super) fn is_full(&self, canvas: (u32, u32)) -> bool {
        *self == Self::full(canvas)
    }
}

/// A frame that is entirely transparent black. Used when a geometry effect
/// leaves nothing on the canvas (e.g. offset 100%). Zeroing RGB as well as
/// alpha matters: the single-track export drops alpha to black.
pub(super) fn transparent_filter() -> String {
    "format=yuva420p,colorchannelmixer=rr=0:gg=0:bb=0:aa=0".to_string()
}

/// A window inside `content`: `x`/`y` are percentages from its top-left and
/// `w`/`h` percentages of its size. Clamped so a hand-edited project cannot
/// crop past the picture.
pub(super) fn crop_content(x: f64, y: f64, w: f64, h: f64, content: Content) -> Content {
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
pub(super) fn scale_content(
    wpct: f64,
    hpct: f64,
    canvas: (u32, u32),
    picture: Picture,
    exact: bool,
) -> (String, Picture) {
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
            ",crop={}:{}:{}:{}:exact=1",
            content.w, content.h, content.x, content.y
        );
    }
    // Exact pass chains run one frame per branch, so pin swscale to one
    // thread: thousands of default-threaded scale contexts exhaust the
    // per-user thread limit before a real clip finishes (ffmpeg's
    // "Failed initializing scaling graph").
    let threads = if exact { ":threads=1" } else { "" };
    chain += &format!(",scale={sw}:{sh}{threads}");
    // The scaled picture can stick out of the canvas: crop the overflow.
    if next.x != sx || next.y != sy || next.w != sw || next.h != sh {
        chain += &format!(
            ",crop={}:{}:{}:{}:exact=1",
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
            mask: picture.mask.scaled(content, sx, sy, kx, ky),
            map,
            changed: true,
        },
    )
}

/// Move the current box toward an edge by `x`/`y` percent of the distance to
/// it. 0 is no move, ±100 puts the picture fully off-canvas (a transparent
/// frame); intermediate values leave the rest of the picture on screen.
pub(super) fn offset_content(
    xpct: f64,
    ypct: f64,
    canvas: (u32, u32),
    picture: Picture,
) -> (String, Picture) {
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
            ",crop={}:{}:{}:{}:exact=1",
            content.w, content.h, content.x, content.y
        );
    }
    if vw != content.w || vh != content.h {
        chain += &format!(",crop={vw}:{vh}:{sx}:{sy}:exact=1");
    }
    chain += &format!(",pad={fw}:{fh}:{}:{}:color=black@0", next.x, next.y);
    (
        chain,
        Picture {
            content: next,
            mask: picture.mask.offset(dx, dy),
            map,
            changed: true,
        },
    )
}
