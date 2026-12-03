//! Validate model step verdicts and derive an item's coverage status.
//!
//! A verdict is a claim about one catalogue step. `sanitize_steps` keeps the
//! strongest claim per step, normalises a shoot header copied from an excerpt,
//! and downgrades a shown/explained/deferred/dropped claim whose quote is not
//! grounded near its cited time. `classify_steps` then derives covered /
//! partial / missing / decision; an unmet optional step is an insert, never a
//! gap.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::excerpts::{TranscriptLine, quote_grounded};
use crate::steps::{Need, Step};

/// The status of one step.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepStatus {
    /// Performed on camera.
    Shown,
    /// Taught in words.
    Explained,
    /// Referred to a separate class/resource.
    Deferred,
    /// Crew/presenter explicitly skipped it.
    Dropped,
    /// Not covered.
    Absent,
}

impl StepStatus {
    /// Lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Shown => "shown",
            Self::Explained => "explained",
            Self::Deferred => "deferred",
            Self::Dropped => "dropped",
            Self::Absent => "absent",
        }
    }

    fn parse(value: &str) -> Self {
        match value.trim().to_lowercase().as_str() {
            "shown" => Self::Shown,
            "explained" => Self::Explained,
            "deferred" => Self::Deferred,
            "dropped" => Self::Dropped,
            _ => Self::Absent,
        }
    }

    fn rank(self) -> u8 {
        match self {
            Self::Shown => 4,
            Self::Explained => 3,
            Self::Deferred => 2,
            Self::Dropped => 1,
            Self::Absent => 0,
        }
    }
}

/// One raw verdict from a model answer.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct RawVerdict {
    /// Step id.
    #[serde(default)]
    pub step: String,
    /// Claimed status.
    #[serde(default)]
    pub status: String,
    /// Shoot/group name.
    #[serde(default)]
    pub shoot: Option<String>,
    /// Cited start.
    #[serde(default)]
    pub start: Option<f64>,
    /// Cited end.
    #[serde(default)]
    pub end: Option<f64>,
    /// Verbatim quote.
    #[serde(default)]
    pub quote: Option<String>,
    /// Short note.
    #[serde(default)]
    pub note: Option<String>,
}

/// One sanitized step verdict.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    /// Step id.
    pub step: String,
    /// Step label.
    pub label: String,
    /// What the step needs.
    pub need: Need,
    /// Optional insert.
    #[serde(default)]
    pub optional: bool,
    /// Final status.
    pub status: StepStatus,
    /// Shoot, when cited.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoot: Option<String>,
    /// Start seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// End seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Quote.
    #[serde(default)]
    pub quote: String,
    /// Note.
    #[serde(default)]
    pub note: String,
    /// Whether the model assessed this step.
    #[serde(default)]
    pub assessed: bool,
    /// A claimed status that failed grounding.
    #[serde(default, skip_serializing_if = "is_false")]
    pub ungrounded: bool,
    /// The status before grounding was rejected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed: Option<StepStatus>,
}

/// Item status derived from the steps.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StepCoverage {
    /// Every required step is met.
    Covered,
    /// Some required steps are unmet.
    Partial,
    /// Every required step is unmet.
    Missing,
    /// A required step was explicitly dropped.
    Decision,
}

/// Classification of an item's verdicts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StepClassification {
    /// Coverage status.
    pub status: StepCoverage,
    /// Step ids met.
    pub met: Vec<String>,
    /// Unmet required steps (not dropped).
    pub missing: Vec<Verdict>,
    /// Explicitly dropped required steps.
    pub dropped: Vec<Verdict>,
    /// Unmet optional steps.
    pub inserts: Vec<Verdict>,
    /// Deferred steps.
    pub deferred: Vec<Verdict>,
    /// Shown/explained evidence with a shoot/time.
    pub evidence: Vec<Verdict>,
    /// Human reasons for the unmet steps.
    pub reasons: Vec<String>,
}

/// Sanitize the model's verdicts against the catalog and transcript.
pub fn sanitize_steps(
    raw: &[RawVerdict],
    steps: &[Step],
    segments: &BTreeMap<String, Vec<TranscriptLine>>,
) -> Vec<Verdict> {
    let mut out = Vec::new();
    for step in steps {
        let mut best: Option<Verdict> = None;
        for raw in raw.iter().filter(|raw| raw.step.trim() == step.id) {
            let mut status = StepStatus::parse(&raw.status);
            let shoot = resolve_shoot(raw.shoot.as_deref(), segments);
            let start = raw.start.filter(|value| value.is_finite());
            let end = match (start, raw.end) {
                (Some(start), Some(end)) if end.is_finite() && end > start => Some(round1(end)),
                (Some(start), _) => Some(round1(start + 5.0)),
                _ => None,
            };
            let quote = collapse(&raw.quote.clone().unwrap_or_default(), 240);
            let note = raw.note.clone().unwrap_or_default().trim().to_string();
            let mut verdict = Verdict {
                step: step.id.clone(),
                label: step.label.clone(),
                need: step.need,
                optional: step.optional,
                status,
                shoot: shoot.clone(),
                start: start.map(round1),
                end,
                quote,
                note: note.chars().take(300).collect(),
                assessed: true,
                ungrounded: false,
                claimed: None,
            };
            if matches!(
                status,
                StepStatus::Shown
                    | StepStatus::Explained
                    | StepStatus::Deferred
                    | StepStatus::Dropped
            ) {
                let grounded = shoot
                    .as_ref()
                    .and_then(|shoot| segments.get(shoot))
                    .zip(start)
                    .is_some_and(|(lines, start)| {
                        quote_grounded(&verdict.quote, lines, start, 90.0, 0.5)
                    });
                if !grounded {
                    verdict.ungrounded = true;
                    verdict.claimed = Some(status);
                    verdict.status = StepStatus::Absent;
                    status = StepStatus::Absent;
                }
            }
            let _ = status;
            if best
                .as_ref()
                .is_none_or(|best| verdict.status.rank() > best.status.rank())
            {
                best = Some(verdict);
            }
        }
        out.push(best.unwrap_or_else(|| Verdict {
            step: step.id.clone(),
            label: step.label.clone(),
            need: step.need,
            optional: step.optional,
            status: StepStatus::Absent,
            shoot: None,
            start: None,
            end: None,
            quote: String::new(),
            note: "not assessed".into(),
            assessed: false,
            ungrounded: false,
            claimed: None,
        }));
    }
    out
}

/// Does a verdict meet the step's requirement?
pub fn step_met(verdict: &Verdict) -> bool {
    match verdict.status {
        StepStatus::Shown | StepStatus::Deferred => true,
        StepStatus::Explained => verdict.need == Need::Explained,
        StepStatus::Dropped | StepStatus::Absent => false,
    }
}

/// Derive the item status from the verdicts.
pub fn classify_steps(verdicts: &[Verdict]) -> StepClassification {
    let required: Vec<&Verdict> = verdicts.iter().filter(|v| !v.optional).collect();
    let unmet: Vec<&Verdict> = required.iter().copied().filter(|v| !step_met(v)).collect();
    let dropped: Vec<Verdict> = unmet
        .iter()
        .filter(|v| v.status == StepStatus::Dropped)
        .map(|v| (*v).clone())
        .collect();
    let missing: Vec<Verdict> = unmet
        .iter()
        .filter(|v| v.status != StepStatus::Dropped)
        .map(|v| (*v).clone())
        .collect();
    let inserts: Vec<Verdict> = verdicts
        .iter()
        .filter(|v| v.optional && !step_met(v))
        .cloned()
        .collect();
    let deferred: Vec<Verdict> = verdicts
        .iter()
        .filter(|v| v.status == StepStatus::Deferred)
        .cloned()
        .collect();
    let evidence: Vec<Verdict> = verdicts
        .iter()
        .filter(|v| {
            matches!(v.status, StepStatus::Shown | StepStatus::Explained)
                && v.shoot.is_some()
                && v.start.is_some()
        })
        .cloned()
        .collect();
    let status = if !dropped.is_empty() {
        StepCoverage::Decision
    } else if !required.is_empty() && unmet.len() == required.len() {
        StepCoverage::Missing
    } else if !unmet.is_empty() {
        StepCoverage::Partial
    } else {
        StepCoverage::Covered
    };
    let reasons = unmet
        .iter()
        .map(|verdict| match verdict.status {
            StepStatus::Dropped => {
                format!("{}: the crew decided to drop it", verdict.label)
            }
            StepStatus::Explained => {
                format!("{}: explained but not shown", verdict.label)
            }
            _ => format!("{}: not covered", verdict.label),
        })
        .collect();
    StepClassification {
        status,
        met: required
            .iter()
            .filter(|v| step_met(v))
            .map(|v| v.step.clone())
            .collect(),
        missing,
        dropped,
        inserts,
        deferred,
        evidence,
        reasons,
    }
}

fn resolve_shoot(
    raw: Option<&str>,
    segments: &BTreeMap<String, Vec<TranscriptLine>>,
) -> Option<String> {
    let raw = raw?.trim();
    if segments.contains_key(raw) {
        return Some(raw.to_string());
    }
    let mut keys: Vec<&String> = segments.keys().collect();
    keys.sort_by_key(|key| std::cmp::Reverse(key.len()));
    keys.iter()
        .find(|key| raw.starts_with(key.as_str()))
        .map(|key| (*key).clone())
}

fn collapse(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    collapsed.chars().take(max).collect()
}

fn round1(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::steps::Need;
    use serde_json::json;

    fn lines() -> BTreeMap<String, Vec<TranscriptLine>> {
        BTreeMap::from([(
            "s1".to_string(),
            vec![
                TranscriptLine {
                    start: 100.0,
                    end: 105.0,
                    text: "Now I am going to iron the freezer paper onto the felt.".into(),
                },
                TranscriptLine {
                    start: 105.0,
                    end: 110.0,
                    text: "One quick iron and this is already sticking.".into(),
                },
            ],
        )])
    }

    fn step(id: &str, label: &str, need: Need, optional: bool) -> Step {
        Step {
            id: id.into(),
            label: label.into(),
            need,
            optional,
            hint: None,
            keywords: Vec::new(),
        }
    }

    fn raw(step: &str, status: &str, start: f64, quote: &str) -> RawVerdict {
        RawVerdict {
            step: step.into(),
            status: status.into(),
            shoot: Some("s1".into()),
            start: Some(start),
            quote: Some(quote.into()),
            ..RawVerdict::default()
        }
    }

    #[test]
    fn the_strongest_verdict_wins_and_headers_are_normalised() {
        let steps = [step("freezer", "freezer", Need::Shown, false)];
        let out = sanitize_steps(
            &[
                RawVerdict {
                    step: "freezer".into(),
                    status: "absent".into(),
                    ..RawVerdict::default()
                },
                RawVerdict {
                    step: "freezer".into(),
                    status: "shown".into(),
                    shoot: Some("s1 00:01:30–00:02:35".into()),
                    start: Some(106.0),
                    quote: Some("One quick iron and this is already sticking.".into()),
                    ..RawVerdict::default()
                },
            ],
            &steps,
            &lines(),
        );
        assert_eq!(out[0].status, StepStatus::Shown);
        assert_eq!(out[0].shoot.as_deref(), Some("s1"));
        assert!(!out[0].ungrounded);
    }

    #[test]
    fn an_ungrounded_claim_is_downgraded_and_missing_steps_are_absent() {
        let steps = [
            step("freezer", "freezer", Need::Shown, false),
            step("other", "other", Need::Shown, false),
        ];
        let out = sanitize_steps(
            &[raw(
                "freezer",
                "shown",
                900.0,
                "pinking shears cut a zigzag edge",
            )],
            &steps,
            &lines(),
        );
        assert_eq!(out[0].status, StepStatus::Absent);
        assert!(out[0].ungrounded);
        assert_eq!(out[0].claimed, Some(StepStatus::Shown));
        assert!(!out[1].assessed);
        assert_eq!(out[1].note, "not assessed");
    }

    #[test]
    fn step_met_requires_shown_or_a_matching_need() {
        let shown = sanitize_steps(
            &[raw(
                "a",
                "shown",
                101.0,
                "iron the freezer paper onto the felt",
            )],
            &[step("a", "A", Need::Explained, false)],
            &lines(),
        );
        assert!(step_met(&shown[0]));
        let explained = sanitize_steps(
            &[raw(
                "a",
                "explained",
                101.0,
                "iron the freezer paper onto the felt",
            )],
            &[step("a", "A", Need::Shown, false)],
            &lines(),
        );
        assert!(!step_met(&explained[0]));
        let explained_need = sanitize_steps(
            &[raw(
                "a",
                "explained",
                101.0,
                "iron the freezer paper onto the felt",
            )],
            &[step("a", "A", Need::Explained, false)],
            &lines(),
        );
        assert!(step_met(&explained_need[0]));
    }

    fn verdict(step: &str, status: StepStatus, optional: bool) -> Verdict {
        Verdict {
            step: step.into(),
            label: step.into(),
            need: Need::Shown,
            optional,
            status,
            shoot: None,
            start: None,
            end: None,
            quote: String::new(),
            note: String::new(),
            assessed: true,
            ungrounded: false,
            claimed: None,
        }
    }

    #[test]
    fn classification_covers_partial_missing_decision_and_inserts() {
        let covered = classify_steps(&[
            verdict("a", StepStatus::Shown, false),
            verdict("b", StepStatus::Shown, false),
        ]);
        assert_eq!(covered.status, StepCoverage::Covered);
        let partial = classify_steps(&[
            verdict("a", StepStatus::Shown, false),
            verdict("b", StepStatus::Absent, false),
        ]);
        assert_eq!(partial.status, StepCoverage::Partial);
        assert_eq!(partial.missing[0].step, "b");
        let missing = classify_steps(&[
            verdict("a", StepStatus::Absent, false),
            verdict("b", StepStatus::Explained, false),
        ]);
        assert_eq!(missing.status, StepCoverage::Missing);
        let decision = classify_steps(&[verdict("stem", StepStatus::Dropped, false)]);
        assert_eq!(decision.status, StepCoverage::Decision);
        assert!(decision.reasons[0].contains("decided to drop"));
        let insert = classify_steps(&[
            verdict("a", StepStatus::Shown, false),
            verdict("extra", StepStatus::Absent, true),
        ]);
        assert_eq!(insert.status, StepCoverage::Covered);
        assert_eq!(insert.inserts[0].step, "extra");
    }

    #[test]
    fn raw_json_parses_the_model_shape() {
        let raw: Vec<RawVerdict> = serde_json::from_value(json!([
            {"step":"a","status":"shown","shoot":"s1","start":1,"quote":"x"}
        ]))
        .expect("raw verdicts");
        assert_eq!(raw[0].step, "a");
    }
}
