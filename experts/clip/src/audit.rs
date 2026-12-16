//! Pure evidence checks over one clip plan.
//!
//! The reference `clipgen audit` probes the rendered files (duplicates,
//! pumping, frame strips). That sampling stays external; this module ports the
//! deterministic checks that need only the plan and optional words/seats:
//! entry/exit word clipping, crop windows across angle cuts, and CAM1 windows
//! that miss every show seat.

use std::path::Path;

use nle_core::Action;
use nle_core::timeline::Effect;
use serde::{Deserialize, Serialize};

use crate::angles::AngleSpan;
use crate::error::Error;
use crate::plan::ClipPlan;
use crate::subjects::{Seats, Subjects};

/// One entry/exit measurement.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct EntryExit {
    /// Source start.
    pub start: f64,
    /// Source end.
    pub end: f64,
    /// Silence before the first whole word.
    pub lead: Option<f64>,
    /// Silence after the last whole word.
    pub tail: Option<f64>,
    /// The window cuts into a word at its start.
    pub clipped_start: bool,
    /// The window cuts into a word at its end.
    pub clipped_end: bool,
    /// The first word follows a sentence boundary or a pause.
    pub sentence_onset: bool,
}

/// A word supplied with the audit.
#[derive(Debug, Clone, Deserialize)]
pub struct Word {
    /// Spoken text.
    #[serde(alias = "text")]
    pub w: String,
    /// Start, source seconds.
    pub start: f64,
    /// End, source seconds.
    pub end: f64,
}

/// The audit result.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct AuditReport {
    /// Human-facing findings.
    pub findings: Vec<String>,
    /// Entry/exit per source range.
    pub entry_exit: Vec<EntryExit>,
    /// Crop windows considered.
    pub crop_windows: usize,
    /// Ranges/windows that were checked.
    pub checked: usize,
}

/// Read a plan and optional inputs, then audit them.
pub fn audit_file(
    plan: &Path,
    words: Option<&Path>,
    subjects: Option<&Path>,
    face_cam: u32,
) -> Result<AuditReport, Error> {
    let bytes = std::fs::read(plan).map_err(|error| Error::Io {
        path: plan.to_path_buf(),
        detail: error.to_string(),
    })?;
    let plan_path = plan;
    // Check the version before deserializing: a stale payload can miss a new
    // required field, and "missing field speed" is a worse error than "this
    // is an older plan schema".
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: plan_path.to_path_buf(),
        detail: error.to_string(),
    })?;
    // `clipgen plan` prints `{portrait,landscape}`; audit the primary plan
    // rather than forcing the caller to extract it first.
    let value = match value.get("portrait") {
        Some(portrait) if value.get("schema").is_none() => portrait.clone(),
        _ => value,
    };
    let schema = value.get("schema").and_then(serde_json::Value::as_str);
    if schema != Some(crate::plan::PLAN_SCHEMA) {
        return Err(Error::Invalid(format!(
            "{} is {} not {}",
            plan_path.display(),
            schema.unwrap_or("missing its schema"),
            crate::plan::PLAN_SCHEMA
        )));
    }
    let plan: ClipPlan = serde_json::from_value(value).map_err(|error| Error::Json {
        path: plan_path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let words = match words {
        Some(path) => read_words(path)?,
        None => Vec::new(),
    };
    let subjects = match subjects {
        Some(path) => Some(crate::subjects::read_subjects(path)?),
        None => None,
    };
    Ok(audit_plan(&plan, &words, subjects.as_ref(), face_cam))
}

/// Read a words file: `{"words":[...]}` or a bare array.
pub fn read_words(path: &Path) -> Result<Vec<Word>, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let value: serde_json::Value = serde_json::from_slice(&bytes).map_err(|error| Error::Json {
        path: path.to_path_buf(),
        detail: error.to_string(),
    })?;
    let rows = value.get("words").cloned().unwrap_or(value);
    let rows = rows
        .as_array()
        .ok_or_else(|| Error::Invalid(format!("{} must be a words array", path.display())))?;
    let mut words = Vec::new();
    for row in rows {
        let object = row
            .as_object()
            .ok_or_else(|| Error::Invalid("each word must be an object".into()))?;
        let text = object
            .get("w")
            .or_else(|| object.get("text"))
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| Error::Invalid("a word needs `w` or `text`".into()))?;
        let start = object
            .get("start")
            .and_then(number)
            .ok_or_else(|| Error::Invalid("a word needs a numeric `start`".into()))?;
        let end = object
            .get("end")
            .and_then(number)
            .ok_or_else(|| Error::Invalid("a word needs a numeric `end`".into()))?;
        words.push(Word {
            w: text.to_string(),
            start,
            end,
        });
    }
    words.sort_by(|left, right| left.start.total_cmp(&right.start));
    Ok(words)
}

fn number(value: &serde_json::Value) -> Option<f64> {
    value
        .as_f64()
        .or_else(|| value.as_str().and_then(|text| text.trim().parse().ok()))
        .filter(|value| value.is_finite())
}

/// Entry/exit report for each `[start, end)` range.
pub fn entry_exit_report(ranges: &[(f64, f64)], words: &[Word]) -> Vec<EntryExit> {
    let mut out = Vec::new();
    for (start, end) in ranges {
        let (start, end) = (*start, *end);
        let inside: Vec<&Word> = words
            .iter()
            .filter(|word| word.start >= start - 0.02 && word.end <= end + 0.02)
            .collect();
        let clipped_start = words
            .iter()
            .find(|word| word.start < start - 0.02 && word.end > start + 0.02);
        let clipped_end = words
            .iter()
            .find(|word| word.start < end - 0.02 && word.end > end + 0.02);
        let first = inside.first().copied();
        let last = inside.last().copied();
        let previous = first.and_then(|first| {
            words
                .iter()
                .rev()
                .find(|word| word.end <= first.start + 0.01)
        });
        let onset = previous.is_none_or(|previous| {
            sentence_end(&previous.w)
                || first.is_some_and(|first| first.start - previous.end >= 1.0)
        });
        out.push(EntryExit {
            start,
            end,
            lead: first.map(|first| round2(first.start - start)),
            tail: last.map(|last| round2(end - last.end)),
            clipped_start: clipped_start.is_some(),
            clipped_end: clipped_end.is_some(),
            sentence_onset: onset,
        });
    }
    out
}

fn round2(value: f64) -> f64 {
    (value * 100.0).round() / 100.0
}

/// One crop window in source seconds with its camera, when known.
#[derive(Debug, Clone, Copy, PartialEq)]
struct AuditWindow {
    from: f64,
    to: f64,
    x: f64,
    w: f64,
    h: f64,
    cam: Option<u32>,
}

fn camera(name: &str) -> Option<u32> {
    name.to_ascii_uppercase()
        .rsplit_once("CAM ")?
        .1
        .split_whitespace()
        .next()?
        .parse()
        .ok()
}

/// Every pasted span's crop window, static or keyed.
fn crop_windows(plan: &ClipPlan) -> Vec<AuditWindow> {
    let candidate_start = nle_core::secs_f64(&plan.candidate.start);
    let candidate_end = nle_core::secs_f64(&plan.candidate.end);
    let spans: Vec<(u32, f64, f64, Option<u32>)> = if plan.angles.is_empty() {
        vec![(
            plan.clip_id,
            candidate_start,
            candidate_end,
            camera(&plan.candidate.asset_name),
        )]
    } else {
        plan.angles
            .iter()
            .enumerate()
            .filter_map(|(index, angle)| {
                Some((
                    plan.clip_id.checked_add(u32::try_from(index).ok()?)?,
                    nle_core::secs_f64(&angle.start),
                    nle_core::secs_f64(&angle.end),
                    camera(&angle.asset_name),
                ))
            })
            .collect()
    };
    let mut out = Vec::new();
    for action in &plan.actions {
        let Action::AddEffect {
            clip,
            effect: Effect::Crop { x, w, h, keys, .. },
            ..
        } = action
        else {
            continue;
        };
        let Some((_, span_start, span_end, cam)) = spans
            .iter()
            .find(|(id, ..)| id == clip)
            .or_else(|| (spans.len() == 1).then(|| &spans[0]))
        else {
            continue;
        };
        if keys.is_empty() {
            out.push(AuditWindow {
                from: *span_start,
                to: *span_end,
                x: *x,
                w: *w,
                h: *h,
                cam: *cam,
            });
            continue;
        }
        for (index, key) in keys.iter().enumerate() {
            let from = *span_start + nle_core::secs_f64(&key.at);
            let to = keys
                .get(index + 1)
                .map(|next| *span_start + nle_core::secs_f64(&next.at))
                .unwrap_or(*span_end);
            if to > from {
                out.push(AuditWindow {
                    from,
                    to,
                    x: key.x,
                    w: key.w,
                    h: key.h,
                    cam: *cam,
                });
            }
        }
    }
    out
}

fn overlap(from: f64, to: f64, angle: &AngleSpan) -> bool {
    let start = nle_core::secs_f64(&angle.start);
    let end = nle_core::secs_f64(&angle.end);
    from < end && to > start
}

fn seat_percent(seats: &Seats) -> Vec<f64> {
    match seats {
        Seats::Single { single } => vec![single * 100.0],
        Seats::Pair { left, right } => vec![left * 100.0, right * 100.0],
    }
}

fn sentence_end(text: &str) -> bool {
    let trimmed = text.trim_end();
    let trimmed = trimmed.strip_suffix('"').unwrap_or(trimmed);
    trimmed.ends_with(['.', '?', '!'])
}

/// Crop-window findings against the angle spans and show seats.
fn crop_findings(
    angles: &[AngleSpan],
    windows: &[AuditWindow],
    subjects: Option<&Subjects>,
    face_cam: u32,
) -> Vec<String> {
    let mut findings = Vec::new();
    for window in windows {
        let hits: Vec<&AngleSpan> = angles
            .iter()
            .filter(|angle| overlap(window.from, window.to, angle))
            .collect();
        let cams: std::collections::BTreeSet<Option<u32>> =
            hits.iter().map(|angle| camera(&angle.asset_name)).collect();
        let assets: std::collections::BTreeSet<u32> =
            hits.iter().map(|angle| angle.asset).collect();
        if hits.len() > 1
            && assets.len() > 1
            && (cams.len() > 1 || cams.iter().all(Option::is_none))
        {
            findings.push(format!(
                "crop window {:.2}-{:.2} spans an angle cut",
                window.from, window.to
            ));
        }
        // A crop that keeps neither axis full is a zoom-in: it spends source
        // resolution on both sides. A target-aspect window keeps one axis at
        // 100% (a vertical source reframed to landscape keeps its width, the
        // 9:16 portrait keeps its height), so it is not a scale.
        if window.w < 100.0 - 1e-9 && window.h < 100.0 - 1e-9 {
            findings.push(format!(
                "crop window {:.2}-{:.2} is scaled (w={:.1}%, h={:.1}%)",
                window.from, window.to, window.w, window.h
            ));
        }
        if window.cam == Some(face_cam)
            && let Some(seats) = subjects.and_then(|subjects| subjects.seats.get(&face_cam))
        {
            let centre = window.x + window.w / 2.0;
            let limit = window.w / 2.0;
            let near = seat_percent(seats)
                .into_iter()
                .any(|seat| (centre - seat).abs() <= limit);
            if !near {
                let seats = seat_percent(seats)
                    .into_iter()
                    .map(|seat| format!("{seat:.1}"))
                    .collect::<Vec<_>>()
                    .join("..");
                findings.push(format!(
                    "CAM1 window {:.2}-{:.2} x={centre:.1} between seats ({seats})",
                    window.from, window.to
                ));
            }
        }
        if (window.to - window.from) < 0.2
            && hits.first().is_some_and(|angle| {
                nle_core::secs_f64(&angle.end) - nle_core::secs_f64(&angle.start) > 0.5
            })
        {
            findings.push(format!(
                "sliver crop window {:.2}-{:.2} ({}ms)",
                window.from,
                window.to,
                ((window.to - window.from) * 1000.0).round()
            ));
        }
    }
    findings
}

fn entry_findings(entries: &[EntryExit]) -> Vec<String> {
    let mut findings = Vec::new();
    for entry in entries {
        if entry.clipped_start {
            findings.push(format!(
                "window {:.2}-{:.2} clips a word at the start",
                entry.start, entry.end
            ));
        }
        if entry.clipped_end {
            findings.push(format!(
                "window {:.2}-{:.2} clips a word at the end",
                entry.start, entry.end
            ));
        }
        if !entry.sentence_onset && entry.lead.is_some() {
            findings.push(format!(
                "window {:.2}-{:.2} starts mid-sentence",
                entry.start, entry.end
            ));
        }
    }
    findings
}

/// Run the plan-level checks.
pub fn audit_plan(
    plan: &ClipPlan,
    words: &[Word],
    subjects: Option<&Subjects>,
    face_cam: u32,
) -> AuditReport {
    let ranges: Vec<(f64, f64)> = plan
        .scope
        .ranges
        .iter()
        .filter_map(|range| match range {
            nle_core::IntentRange::Source { start, end, .. } => {
                Some((nle_core::secs_f64(start), nle_core::secs_f64(end)))
            }
            nle_core::IntentRange::Timeline { .. } => None,
        })
        .collect();
    let entry_exit = if words.is_empty() {
        Vec::new()
    } else {
        entry_exit_report(&ranges, words)
    };
    let mut findings = entry_findings(&entry_exit);
    if !words.is_empty() && ranges.is_empty() {
        findings.push("scope has no source range; word checks skipped".into());
    }

    let windows = crop_windows(plan);
    let checked = entry_exit.len() + windows.len();
    findings.extend(crop_findings(&plan.angles, &windows, subjects, face_cam));

    AuditReport {
        findings,
        entry_exit,
        crop_windows: windows.len(),
        checked,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::subjects::Seats;

    fn word(w: &str, start: f64, end: f64) -> Word {
        Word {
            w: w.into(),
            start,
            end,
        }
    }

    fn window(from: f64, to: f64, x: f64, w: f64, h: f64, cam: Option<u32>) -> AuditWindow {
        AuditWindow {
            from,
            to,
            x,
            w,
            h,
            cam,
        }
    }

    fn angle(asset: u32, name: &str, start: f64, end: f64) -> AngleSpan {
        AngleSpan {
            asset,
            asset_name: name.into(),
            start: nle_core::Seconds::new((start * 1000.0) as i64, 1000),
            end: nle_core::Seconds::new((end * 1000.0) as i64, 1000),
        }
    }

    #[test]
    fn entry_exit_flags_a_clipped_word_and_a_sentence_onset() {
        let words = [word("Hello.", 0.0, 1.0), word("world", 1.0, 2.0)];
        let clipped = entry_exit_report(&[(0.5, 1.5)], &words);
        assert!(clipped[0].clipped_start);
        assert!(clipped[0].clipped_end);
        assert_eq!(clipped[0].lead, None);

        let whole = entry_exit_report(&[(1.0, 2.0)], &words);
        assert!(!whole[0].clipped_start);
        assert!(!whole[0].clipped_end);
        assert_eq!(whole[0].lead, Some(0.0));
        assert_eq!(whole[0].tail, Some(0.0));
        assert!(whole[0].sentence_onset, "Hello. ends the previous sentence");
    }

    #[test]
    fn a_crop_window_across_a_cut_is_flagged() {
        let angles = [
            angle(1, "show CAM 1 01.mp4", 0.0, 5.0),
            angle(2, "show CAM 2 01.mp4", 5.0, 10.0),
        ];
        let findings = crop_findings(
            &angles,
            &[window(4.0, 6.0, 34.0, 31.6, 100.0, Some(1))],
            None,
            1,
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("spans an angle cut")),
            "{findings:?}"
        );
    }

    #[test]
    fn a_cam1_window_that_misses_both_seats_is_flagged() {
        use std::collections::BTreeMap;
        let mut seats = BTreeMap::new();
        seats.insert(
            1,
            Seats::Pair {
                left: 0.30,
                right: 0.70,
            },
        );
        let subjects = Subjects {
            version: 1,
            seats,
            work: BTreeMap::new(),
            samples: 1,
        };
        let angles = [angle(1, "show CAM 1 01.mp4", 0.0, 10.0)];
        let between = crop_findings(
            &angles,
            &[window(0.0, 5.0, 34.2, 31.6, 100.0, Some(1))],
            Some(&subjects),
            1,
        );
        assert!(
            between
                .iter()
                .any(|finding| finding.contains("between seats")),
            "{between:?}"
        );
        let on_seat = crop_findings(
            &angles,
            &[window(0.0, 5.0, 54.2, 31.6, 100.0, Some(1))],
            Some(&subjects),
            1,
        );
        assert!(
            !on_seat
                .iter()
                .any(|finding| finding.contains("between seats")),
            "{on_seat:?}"
        );
        let scaled = crop_findings(
            &angles,
            &[window(0.0, 5.0, 54.2, 28.4, 90.0, Some(1))],
            Some(&subjects),
            1,
        );
        assert!(scaled.iter().any(|finding| finding.contains("scaled")));
    }

    #[test]
    fn a_target_aspect_width_window_is_not_a_scale() {
        // The 9:16 portrait window keeps full height and crops width; only a
        // window that keeps neither axis full is a zoom-in.
        let findings = crop_findings(
            &[],
            &[window(0.0, 5.0, 34.2, 31.640_625, 100.0, Some(1))],
            None,
            1,
        );
        assert!(
            !findings.iter().any(|finding| finding.contains("scaled")),
            "{findings:?}"
        );
    }

    #[test]
    fn a_target_aspect_height_window_is_not_a_scale() {
        // A vertical source reframed to the landscape sequence keeps its full
        // width, so it is not a zoom-in even though the height is cropped.
        let findings = crop_findings(
            &[],
            &[window(0.0, 5.0, 0.0, 100.0, 31.640_625, Some(1))],
            None,
            1,
        );
        assert!(
            !findings.iter().any(|finding| finding.contains("scaled")),
            "{findings:?}"
        );
    }

    #[test]
    fn words_accept_text_and_string_times() {
        let dir = tempfile::tempdir().expect("temp dir");
        let path = dir.path().join("words.json");
        std::fs::write(&path, r#"{"words":[{"text":"hi","start":"0","end":"1"}]}"#).expect("words");
        let words = read_words(&path).expect("read");
        assert_eq!(words[0].w, "hi");
        assert_eq!(words[0].end, 1.0);
    }

    #[test]
    fn a_single_camera_crop_checks_the_seat() {
        use std::collections::BTreeMap;
        let mut seats = BTreeMap::new();
        seats.insert(
            1,
            Seats::Pair {
                left: 0.30,
                right: 0.70,
            },
        );
        let subjects = Subjects {
            version: 1,
            seats,
            work: BTreeMap::new(),
            samples: 1,
        };
        let findings = crop_findings(
            &[],
            &[window(0.0, 5.0, 34.2, 31.6, 100.0, Some(1))],
            Some(&subjects),
            1,
        );
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("between seats")),
            "{findings:?}"
        );
    }

    #[test]
    fn two_parts_of_the_same_camera_are_not_a_cut() {
        let angles = [
            angle(1, "show CAM 1 01.mp4", 0.0, 5.0),
            angle(2, "show CAM 1 02.mp4", 5.0, 10.0),
        ];
        let findings = crop_findings(
            &angles,
            &[window(4.0, 6.0, 34.0, 31.6, 100.0, Some(1))],
            None,
            1,
        );
        assert!(
            !findings
                .iter()
                .any(|finding| finding.contains("spans an angle cut")),
            "{findings:?}"
        );
    }

    #[test]
    fn a_mid_sentence_entry_is_reported() {
        let entries = [EntryExit {
            start: 1.0,
            end: 2.0,
            lead: Some(0.0),
            tail: Some(0.0),
            clipped_start: false,
            clipped_end: false,
            sentence_onset: false,
        }];
        let findings = entry_findings(&entries);
        assert!(
            findings
                .iter()
                .any(|finding| finding.contains("mid-sentence")),
            "{findings:?}"
        );
    }
}
