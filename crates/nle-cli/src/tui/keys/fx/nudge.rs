//! Pure keyboard-nudge math for numeric effect and effect-key form fields:
//! clean formatting, model-bound clamping, and per-kind field updates.

use super::super::super::state::Nudge;

/// One field change computed by the pure nudge helper. `rel` is the field's
/// parameter index (0-based within the effect kind, before any key time field).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ParamUpdate {
    pub(crate) rel: usize,
    pub(crate) value: f64,
    pub(crate) text: String,
}

/// A clean decimal string (six places max, no trailing zeros or float noise).
pub(crate) fn clean_text(value: f64) -> String {
    let s = format!("{value:.6}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        "0".to_string()
    } else {
        s.to_string()
    }
}

/// Parse back the formatted value so the model and the form agree exactly.
fn parsed_clean(value: f64) -> f64 {
    let text = clean_text(value);
    text.parse().unwrap_or(value)
}

/// Clamp `base + delta` to `[min, max]`, returning the clean model value and
/// the string shown in the field.
pub(crate) fn clamped(base: f64, delta: f64, min: f64, max: f64) -> (f64, String) {
    let raw = if min > max {
        max
    } else {
        (base + delta).clamp(min, max)
    };
    let text = clean_text(raw);
    (parsed_clean(raw), text)
}

/// One pure nudge request. `current` is the parameter snapshot before the edit
/// (`[x,y,w,h]` for crop, `[w,h]` for scale, `[x,y]` for offset,
/// `[x,y,w,h,feather]` for matte, the seven eq values for eq).
#[derive(Debug, Clone, Copy)]
pub(crate) struct NudgeRequest<'a> {
    pub(crate) kind: &'a str,
    pub(crate) rel: usize,
    pub(crate) base: f64,
    pub(crate) delta: f64,
    pub(crate) spec: Nudge,
    pub(crate) current: &'a [f64],
    pub(crate) lock: bool,
    pub(crate) aspect: f64,
}

/// The pure per-kind nudge: bounds, aspect lock and clean formatting.
pub(crate) fn nudge_param(req: NudgeRequest<'_>) -> Vec<ParamUpdate> {
    let NudgeRequest {
        kind,
        rel,
        base,
        delta,
        spec,
        current,
        lock,
        aspect,
    } = req;
    let one = |rel, value: f64, text: String| vec![ParamUpdate { rel, value, text }];
    match kind {
        "crop" => {
            if current.len() < 4 || rel > 3 {
                return Vec::new();
            }
            let (min, max) = match rel {
                0 => (0.0, (100.0 - current[2]).max(0.0)),
                1 => (0.0, (100.0 - current[3]).max(0.0)),
                2 => (1.0, (100.0 - current[0]).max(1.0)),
                3 => (1.0, (100.0 - current[1]).max(1.0)),
                _ => return Vec::new(),
            };
            let (value, text) = clamped(base, delta, min, max);
            one(rel, value, text)
        }
        "scale" => {
            if current.len() < 2 || rel > 1 {
                return Vec::new();
            }
            if lock && aspect.is_finite() && aspect > 0.0 {
                if rel == 0 {
                    let lo = 1.0_f64.max(aspect);
                    let hi = 1000.0_f64.min(aspect * 1000.0);
                    let (w, wt) = clamped(base, delta, lo, hi);
                    let (h, ht) = clamped(w / aspect, 0.0, 1.0, 1000.0);
                    vec![
                        ParamUpdate {
                            rel: 0,
                            value: w,
                            text: wt,
                        },
                        ParamUpdate {
                            rel: 1,
                            value: h,
                            text: ht,
                        },
                    ]
                } else {
                    let lo = 1.0_f64.max(1.0 / aspect);
                    let hi = 1000.0_f64.min(1000.0 / aspect);
                    let (h, ht) = clamped(base, delta, lo, hi);
                    let (w, wt) = clamped(h * aspect, 0.0, 1.0, 1000.0);
                    vec![
                        ParamUpdate {
                            rel: 0,
                            value: w,
                            text: wt,
                        },
                        ParamUpdate {
                            rel: 1,
                            value: h,
                            text: ht,
                        },
                    ]
                }
            } else {
                let (min, max) = spec.bounds().unwrap_or((1.0, 1000.0));
                let (value, text) = clamped(base, delta, min, max);
                one(rel, value, text)
            }
        }
        "matte" => {
            if current.len() < 5 || rel > 4 {
                return Vec::new();
            }
            let (min, max) = match rel {
                0 => (0.0, (100.0 - current[2]).max(0.0)),
                1 => (0.0, (100.0 - current[3]).max(0.0)),
                2 => (1.0, (100.0 - current[0]).max(1.0)),
                3 => (1.0, (100.0 - current[1]).max(1.0)),
                4 => (0.0, 100.0),
                _ => return Vec::new(),
            };
            let (value, text) = clamped(base, delta, min, max);
            one(rel, value, text)
        }
        "offset" | "eq" => {
            let Some((min, max)) = spec.bounds() else {
                return Vec::new();
            };
            let (value, text) = clamped(base, delta, min, max);
            one(rel, value, text)
        }
        _ => Vec::new(),
    }
}
