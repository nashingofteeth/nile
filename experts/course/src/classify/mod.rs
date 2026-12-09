//! First-pass transcript classification and the step override.
//!
//! The transcript pass sees chunk-level hits only: is the item spoken, is it
//! demonstrated, is the delivery unclear? Delivery flags explain a re-record;
//! they are not the item status. The step pass then judges every take and
//! replaces the transcript status, while keeping a delivery flag when the
//! cited take itself is flawed. `apply_visual` can only mark footage unusable
//! or ask for a sheet check; it never upgrades craft detail.

pub(crate) mod cv;
pub(crate) mod verdicts;
pub(crate) mod visual;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use self::verdicts::{StepClassification, StepCoverage, Verdict, classify_steps};
use crate::excerpts::Hit;
use crate::outline::{self, OutlineItem};

/// Minimum hit/signal confidence.
pub const MIN_CONFIDENCE: f64 = 0.3;

/// A first-pass item status.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ItemStatus {
    /// Demonstrated and clear.
    Covered,
    /// Some steps are missing.
    Partial,
    /// Spoken about, not demonstrated.
    TalkOnly,
    /// The picture is black on the work cams.
    Unusable,
    /// No clear take exists.
    UnclearDelivery,
    /// No spoken evidence.
    Missing,
    /// The crew explicitly dropped a step.
    Decision,
}

impl ItemStatus {
    /// Lowercase status name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Covered => "covered",
            Self::Partial => "partial",
            Self::TalkOnly => "talk-only",
            Self::Unusable => "unusable",
            Self::UnclearDelivery => "unclear-delivery",
            Self::Missing => "missing",
            Self::Decision => "decision",
        }
    }
}

impl From<StepCoverage> for ItemStatus {
    fn from(value: StepCoverage) -> Self {
        match value {
            StepCoverage::Covered => Self::Covered,
            StepCoverage::Partial => Self::Partial,
            StepCoverage::Missing => Self::Missing,
            StepCoverage::Decision => Self::Decision,
        }
    }
}

/// How clear the teaching take is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Clarity {
    /// A clean take exists.
    Clear,
    /// Fluffed or unclear.
    Unclear,
    /// The explanation contradicts itself.
    Contradictory,
}

/// One chunk-level signal.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Signal {
    /// `missing-step` or another signal name.
    #[serde(rename = "type", default)]
    pub kind: String,
    /// Shoot/group name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoot: Option<String>,
    /// Absolute source start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Absolute source end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Verbatim quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Model confidence (0..1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    /// Fields the model supplied beyond the known shape.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// Transcript evidence for one item.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Evidence {
    /// Chunk hits.
    #[serde(default)]
    pub hits: Vec<Hit>,
    /// Chunk signals.
    #[serde(default)]
    pub signals: Vec<Signal>,
    /// Transcript notes for the item.
    #[serde(default)]
    pub notes: Vec<String>,
}

/// One fluffed line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flub {
    /// Shoot/group name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoot: Option<String>,
    /// Absolute source start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Absolute source end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Verbatim quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Model note.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// One unclear teaching line.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UnclearTeach {
    /// Shoot/group name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shoot: Option<String>,
    /// Absolute source start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start: Option<f64>,
    /// Absolute source end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Verbatim quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

/// Delivery flags and the lines they refer to.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Delivery {
    /// A take must be re-recorded.
    #[serde(default)]
    pub needs_rerecord: bool,
    /// The strongest clear take is itself fumbled.
    #[serde(default)]
    pub clear_fumbled: bool,
    /// Unclear teaching lines.
    #[serde(default)]
    pub unclear_teach: Vec<UnclearTeach>,
    /// Fluffed lines, editorial cuts removed.
    #[serde(default)]
    pub flubs: Vec<Flub>,
}

/// A visual verdict for the item's sampled windows.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Visual {
    /// `live`, `static`, `unusable` or `unknown`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verdict: Option<String>,
    /// Share of samples that are live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_share: Option<f64>,
    /// Share of samples with motion.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub motion_share: Option<f64>,
    /// Share of samples that are black.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub black_share: Option<f64>,
    /// Sampling detail the model/sidecar supplied.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One item's classification.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Classification {
    /// Final status.
    pub status: ItemStatus,
    /// Transcript-only status before steps/visual.
    pub underlying: ItemStatus,
    /// Any spoken evidence.
    pub spoken: bool,
    /// A demo/chunk shows the work.
    pub demo: bool,
    /// Delivery clarity.
    pub clarity: Clarity,
    /// Short flags for reports and pickups.
    pub flags: Vec<String>,
    /// Human reasons for the status.
    pub reasons: Vec<String>,
    /// Hits that passed the confidence gate.
    pub hits: Vec<Hit>,
    /// All flub hits.
    pub flubs: Vec<Hit>,
    /// Signals that passed the confidence gate.
    pub signals: Vec<Signal>,
    /// A clean teaching take exists.
    pub has_clear_teach: bool,
    /// Any teaching take exists.
    pub has_teach: bool,
    /// Catalog demo style (`show` or `hands`).
    pub demo_style: String,
    /// Delivery analysis.
    pub delivery: Delivery,
    /// Sanitized step verdicts, after the step pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<Vec<Verdict>>,
    /// Derived step result, after the step pass.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_result: Option<StepClassification>,
    /// Visual check, after `apply_visual`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub visual: Option<Visual>,
}

/// Classify one item from chunk evidence.
pub fn classify_transcript(item: &OutlineItem, evidence: &Evidence) -> Classification {
    let hits: Vec<Hit> = evidence
        .hits
        .iter()
        .filter(|hit| hit.confidence.unwrap_or(0.0) >= MIN_CONFIDENCE)
        .cloned()
        .collect();
    let signals: Vec<Signal> = evidence
        .signals
        .iter()
        .filter(|signal| signal.confidence.unwrap_or(1.0) >= MIN_CONFIDENCE)
        .cloned()
        .collect();
    let is_kind = |hit: &Hit, kind: &str| hit.kind.as_deref() == Some(kind);
    let teach: Vec<&Hit> = hits
        .iter()
        .filter(|hit| is_kind(hit, "teach") || is_kind(hit, "demo"))
        .collect();
    let has_teach = !teach.is_empty();
    let mentions: Vec<&Hit> = hits.iter().filter(|hit| is_kind(hit, "mention")).collect();
    let flubs: Vec<Hit> = hits
        .iter()
        .filter(|hit| is_kind(hit, "flub"))
        .cloned()
        .collect();
    let spoken = !teach.is_empty() || !mentions.is_empty();
    let demo = teach.iter().any(|hit| is_kind(hit, "demo"));
    let contradictory = teach
        .iter()
        .any(|hit| hit.clarity.as_deref() == Some("contradictory"));
    let mut clear_hits: Vec<&Hit> = teach
        .iter()
        .copied()
        .filter(|hit| {
            !matches!(
                hit.clarity.as_deref(),
                Some("unclear") | Some("contradictory")
            )
        })
        .collect();
    clear_hits.sort_by(|a, b| {
        b.confidence
            .unwrap_or(0.0)
            .total_cmp(&a.confidence.unwrap_or(0.0))
    });
    let has_clear_teach = !clear_hits.is_empty();
    let unclear_teach: Vec<UnclearTeach> = teach
        .iter()
        .filter(|hit| hit.clarity.as_deref() == Some("unclear"))
        .map(|hit| UnclearTeach {
            shoot: Some(hit.shoot.clone()),
            start: Some(hit.start),
            end: hit.end,
            quote: hit.quote.clone(),
        })
        .collect();
    let best_clear_note = clear_hits
        .first()
        .and_then(|hit| hit.note.as_deref())
        .unwrap_or("");
    let clear_fumbled = fumbled_note(best_clear_note);
    let unclear = contradictory || !flubs.is_empty() || !unclear_teach.is_empty();
    let clarity = if contradictory {
        Clarity::Contradictory
    } else if unclear {
        Clarity::Unclear
    } else {
        Clarity::Clear
    };
    let needs_rerecord =
        spoken && (contradictory || (has_teach && !has_clear_teach) || clear_fumbled);
    let mut top_notes = hits.clone();
    top_notes.sort_by(|a, b| {
        b.confidence
            .unwrap_or(0.0)
            .total_cmp(&a.confidence.unwrap_or(0.0))
    });
    top_notes.truncate(2);
    let top_notes = top_notes
        .iter()
        .map(|hit| hit.note.clone().unwrap_or_default())
        .collect::<Vec<_>>()
        .join("; ");
    let gap_notes = top_notes
        .split(['.', ';'])
        .map(str::trim)
        .filter(|note| !note.is_empty())
        .filter(|note| !contains_word(&note.to_lowercase(), "chunk"))
        .filter(|note| {
            let note = note.to_lowercase();
            !note.contains("at this point") && !note.contains("at this stage")
        })
        .filter(|note| {
            let note = note.to_lowercase();
            ![
                "alternative",
                "optional",
                "variation",
                "variant",
                "second method",
                "preferred method",
            ]
            .iter()
            .any(|word| note.contains(word))
        })
        .filter(|note| !(end_topic(note) && item.id != "stitch.end" && item.id != "stitch.start"))
        .collect::<Vec<_>>()
        .join("; ");
    // The reference checks every raw signal here, not only the confidence-
    // filtered list it prints.
    let signals_gap = evidence.signals.iter().any(|signal| {
        if signal.kind != "missing-step" {
            return false;
        }
        let strong: Vec<String> = outline::strong_keywords(&item.id)
            .iter()
            .map(|keyword| (*keyword).to_string())
            .collect();
        outline::has_strong_keyword(signal.quote.as_deref().unwrap_or(""), &strong)
    });
    let missing_steps = missing_step_note(&gap_notes) || signals_gap;

    let underlying = if !spoken {
        ItemStatus::Missing
    } else if missing_steps {
        ItemStatus::Partial
    } else if !demo {
        ItemStatus::TalkOnly
    } else {
        ItemStatus::Covered
    };
    let mut flags = Vec::new();
    match underlying {
        ItemStatus::Missing => flags.push("missing".into()),
        ItemStatus::TalkOnly => flags.push("talk-only".into()),
        ItemStatus::Partial => flags.push("partial".into()),
        _ => {}
    }
    if needs_rerecord && spoken {
        flags.push("unclear-delivery".into());
    }
    let mut reasons = Vec::new();
    match underlying {
        ItemStatus::Missing => reasons.push("no spoken evidence for this item".into()),
        ItemStatus::TalkOnly => reasons.push("mentioned/explained without a demonstration".into()),
        ItemStatus::Partial => {
            reasons.push("explanation refers to steps that are not shown".into())
        }
        _ => {}
    }
    if needs_rerecord && spoken {
        reasons.push(
            "one or more takes are fluffed or unclear (re-record those lines, keep the good take)"
                .into(),
        );
    }
    if clarity == Clarity::Contradictory {
        reasons.push("the explanation contradicts itself".into());
    }
    let status = if !spoken {
        ItemStatus::Missing
    } else if clarity == Clarity::Contradictory || (has_teach && !has_clear_teach) {
        ItemStatus::UnclearDelivery
    } else {
        underlying
    };
    let delivery_flubs = flubs
        .iter()
        .filter(|hit| !editorial(hit.quote.as_deref().unwrap_or("")))
        .map(|hit| Flub {
            shoot: Some(hit.shoot.clone()),
            start: Some(hit.start),
            end: hit.end,
            quote: hit.quote.clone(),
            note: hit.note.clone(),
        })
        .collect();
    Classification {
        status,
        underlying,
        spoken,
        demo,
        clarity,
        flags,
        reasons,
        hits,
        flubs,
        signals,
        has_clear_teach,
        has_teach,
        demo_style: item.demo_style.clone(),
        delivery: Delivery {
            needs_rerecord: needs_rerecord && spoken,
            clear_fumbled,
            unclear_teach,
            flubs: delivery_flubs,
        },
        steps: None,
        step_result: None,
        visual: None,
    }
}

/// Fold in the visual check. Only `unusable` changes the status.
pub fn apply_visual(mut cls: Classification, visual: Option<Visual>) -> Classification {
    let Some(visual) = visual else {
        cls.visual = None;
        return cls;
    };
    if visual.verdict.as_deref() == Some("unusable") && cls.status != ItemStatus::Missing {
        if !cls.flags.iter().any(|flag| flag == "unusable") {
            cls.flags.push("unusable".into());
        }
        cls.reasons
            .push("the sampled footage is black on the work cams".into());
        cls.status = ItemStatus::Unusable;
    }
    if visual.verdict.as_deref() == Some("static") {
        if !cls.flags.iter().any(|flag| flag == "check-visual") {
            cls.flags.push("check-visual".into());
        }
        cls.reasons
            .push("the work cams look frozen in the sampled windows — check the sheet".into());
    }
    cls.visual = Some(visual);
    cls
}

/// Classify every catalog item from a per-item evidence map.
pub fn classify_all(
    items: &[OutlineItem],
    evidence: &BTreeMap<String, Evidence>,
    visuals: &BTreeMap<String, Visual>,
) -> BTreeMap<String, Classification> {
    items
        .iter()
        .map(|item| {
            let base =
                classify_transcript(item, &evidence.get(&item.id).cloned().unwrap_or_default());
            (
                item.id.clone(),
                apply_visual(base, visuals.get(&item.id).cloned()),
            )
        })
        .collect()
}

/// Replace the transcript status with the step verdicts.
pub fn apply_steps(mut cls: Classification, verdicts: &[Verdict]) -> Classification {
    if verdicts.is_empty() {
        return cls;
    }
    let result = classify_steps(verdicts);
    let status = ItemStatus::from(result.status);
    let mut flags: Vec<String> = cls
        .flags
        .into_iter()
        .filter(|flag| !matches!(flag.as_str(), "missing" | "partial" | "talk-only"))
        .collect();
    if status != ItemStatus::Covered {
        add_flag(&mut flags, status.as_str());
    }
    if !result.inserts.is_empty() {
        add_flag(&mut flags, "insert");
    }
    let keep_delivery = matches!(status, ItemStatus::Covered | ItemStatus::Partial);
    let delivery = if keep_delivery {
        delivery_on_take(&cls.delivery, &result.evidence)
    } else {
        Delivery {
            needs_rerecord: false,
            ..cls.delivery.clone()
        }
    };
    if !delivery.needs_rerecord {
        flags.retain(|flag| flag != "unclear-delivery");
    }
    let mut reasons = result.reasons.clone();
    if delivery.needs_rerecord {
        reasons.extend(
            cls.reasons
                .iter()
                .filter(|reason| reason.contains("fluffed") || reason.contains("contradicts"))
                .cloned(),
        );
    }
    cls.status = status;
    cls.underlying = status;
    cls.flags = flags;
    cls.reasons = reasons;
    cls.steps = Some(verdicts.to_vec());
    cls.step_result = Some(result);
    cls.delivery = delivery;
    cls
}

fn add_flag(flags: &mut Vec<String>, flag: &str) {
    if !flags.iter().any(|existing| existing == flag) {
        flags.push(flag.to_string());
    }
}

/// Only flaws on the cited take can force a re-record.
fn delivery_on_take(delivery: &Delivery, evidence: &[Verdict]) -> Delivery {
    let best = evidence
        .iter()
        .find(|verdict| verdict.status == crate::verdicts::StepStatus::Shown)
        .or_else(|| evidence.first());
    let Some(best) = best else {
        return delivery.clone();
    };
    let Some(start) = best.start else {
        return delivery.clone();
    };
    let on_take = |shoot: &Option<String>, cited: Option<f64>| {
        shoot == &best.shoot && cited.is_some_and(|value| (value - start).abs() <= 180.0)
    };
    let flubs: Vec<Flub> = delivery
        .flubs
        .iter()
        .filter(|flub| on_take(&flub.shoot, flub.start))
        .cloned()
        .collect();
    let unclear_teach: Vec<UnclearTeach> = delivery
        .unclear_teach
        .iter()
        .filter(|teach| on_take(&teach.shoot, teach.start))
        .cloned()
        .collect();
    Delivery {
        needs_rerecord: delivery.needs_rerecord && (!flubs.is_empty() || !unclear_teach.is_empty()),
        clear_fumbled: delivery.clear_fumbled,
        unclear_teach,
        flubs,
    }
}

fn missing_step_note(note: &str) -> bool {
    let note = note.to_lowercase();
    if [
        "missing step",
        "didn't show",
        "didnt show",
        "doesn't show",
        "doesnt show",
        "does not show",
        "not shown",
        "never show",
        "forgot",
        "skipped",
        "skips",
        "deferred",
        "future video",
        "later one",
        "no verbal",
        "not explained",
    ]
    .iter()
    .any(|phrase| note.contains(phrase))
    {
        return true;
    }
    let mut rest = note.as_str();
    while let Some(index) = rest.find("no ") {
        let tail = &rest[index + 3..];
        if shown_within_window(tail) {
            return true;
        }
        let advance = tail
            .chars()
            .next()
            .map(char::len_utf8)
            .unwrap_or_else(|| tail.len());
        rest = &tail[advance..];
    }
    false
}

/// `no .{0,80}shown`: dot counts UTF-16 units and stops at a line break.
fn shown_within_window(tail: &str) -> bool {
    let mut used = 0_usize;
    for (offset, character) in tail.char_indices() {
        if used > 80 || is_line_terminator(character) {
            break;
        }
        if tail[offset..].starts_with("shown") {
            return true;
        }
        used += character.len_utf16();
    }
    false
}

fn is_line_terminator(character: char) -> bool {
    matches!(character, '\n' | '\r' | '\u{2028}' | '\u{2029}')
}

/// ASCII word-boundary match, like the reference `\bchunk\b`.
fn contains_word(text: &str, word: &str) -> bool {
    text.match_indices(word).any(|(index, matched)| {
        let before = text[..index].chars().next_back();
        let after = text[index + matched.len()..].chars().next();
        !before.is_some_and(is_word) && !after.is_some_and(is_word)
    })
}

fn is_word(character: char) -> bool {
    character.is_ascii_alphanumeric() || character == '_'
}

fn fumbled_note(note: &str) -> bool {
    let note = note.to_lowercase();
    [
        "fumbled",
        "corrected mid",
        "abandon",
        "bad example",
        "messed",
        "confus",
        "unclear",
        "re-record",
        "redo",
    ]
    .iter()
    .any(|word| note.contains(word))
}

fn end_topic(note: &str) -> bool {
    let note = note.to_lowercase();
    ["finishing", "securing", "bury", "tail"]
        .iter()
        .any(|word| note.contains(word))
}

fn editorial(quote: &str) -> bool {
    let quote = quote.to_lowercase();
    [
        "cut this",
        "cut it",
        "leave it out",
        "not doing",
        "unsure about",
        "we only have",
        "ending a stitch left",
        "drop this",
    ]
    .iter()
    .any(|phrase| quote.contains(phrase))
}

#[cfg(test)]
#[path = "classify_tests.rs"]
mod tests;
