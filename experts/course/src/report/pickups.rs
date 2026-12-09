//! Pickup synthesis: turn per-item coverage into an actionable shot list.
//!
//! A pickup is what someone has to shoot or re-record. One item can produce
//! more than one (a covered stitch with a fluffed take -> a narration
//! re-record; a covered tool with an optional close-up -> an insert). Grouping
//! is by setup, because the pickup day is organised by what has to be on the
//! table. Editorial cuts are decisions, listed apart.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::classify::Delivery;
use crate::excerpts::Hit;
use crate::merge::shoot_cmp;
use crate::steps::{self, Need};
use crate::verdicts::{StepClassification, StepStatus, Verdict};

const STEP_MIN_SHOWN: u32 = 5;
const STEP_MIN_EXPLAINED: u32 = 3;

const SETUP_ORDER: [&str; 9] = [
    "Felt samples",
    "Floss & wax",
    "Needles & threaders",
    "Cutting tools",
    "Glue",
    "Stitch sample set",
    "Templates & freezer paper",
    "Construction demo",
    "Safety eyes & stuffing",
];

/// One classified coverage item, as needed for pickup synthesis.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickupItem {
    /// Outline id.
    #[serde(default)]
    pub id: String,
    /// Human title.
    #[serde(default)]
    pub title: String,
    /// Section.
    #[serde(default)]
    pub section: String,
    /// Expected demonstration.
    #[serde(default)]
    pub expect: String,
    /// Final status.
    #[serde(default)]
    pub status: String,
    /// Human reasons.
    #[serde(default)]
    pub reasons: Vec<String>,
    /// Step result, when the step pass ran.
    #[serde(default)]
    pub step_result: Option<StepClassification>,
    /// Delivery analysis.
    #[serde(default)]
    pub delivery: Option<Delivery>,
    /// Step verdicts.
    #[serde(default)]
    pub steps: Vec<Verdict>,
    /// Merged hits.
    #[serde(default)]
    pub hits: Vec<Hit>,
    /// Visual check.
    #[serde(default)]
    pub visual: Option<crate::classify::Visual>,
    /// Whether a cached visual result is stale.
    #[serde(default)]
    pub visual_stale: bool,
    /// Editing brief override.
    #[serde(default)]
    pub brief: Option<Vec<String>>,
    /// Optional-insert reason override.
    #[serde(default)]
    pub insert_reason: Option<String>,
}

/// One piece of supporting evidence.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickupEvidence {
    /// Shoot/group.
    pub shoot: Option<String>,
    /// Start seconds.
    pub start: Option<f64>,
    /// End seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end: Option<f64>,
    /// Verbatim quote.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Step status or hit kind.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Step label, when this is a step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<String>,
}

/// One shoot/list entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Pickup {
    /// Stable pickup id.
    pub id: String,
    /// Owning item id.
    pub item_id: String,
    /// Item title.
    pub title: String,
    /// Section.
    pub section: String,
    /// Setup group.
    pub setup: String,
    /// Pickup type.
    #[serde(rename = "type")]
    pub kind: String,
    /// Human label.
    pub label: String,
    /// P1, P2 or Decide.
    pub priority: String,
    /// Item status.
    pub status: String,
    /// Why this pickup exists.
    pub reason: String,
    /// What to shoot.
    pub action: String,
    /// Rough minutes.
    pub minutes: u32,
    /// Estimate if a decision is kept.
    pub if_kept: Option<u32>,
    /// Step list if a decision is kept.
    pub keep: Option<String>,
    /// Editing brief.
    #[serde(default)]
    pub brief: Option<Vec<String>>,
    /// Supporting evidence.
    pub evidence: Vec<PickupEvidence>,
    /// Delivery detail for a re-record.
    pub delivery: Option<Delivery>,
    /// Contact sheet path.
    pub sheet: Option<String>,
}

/// A setup group of pickups.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickupGroup {
    /// Setup name.
    pub setup: String,
    /// Pickups in the group.
    pub pickups: Vec<Pickup>,
    /// Total minutes.
    pub minutes: u32,
    /// P1 count.
    pub p1: usize,
}

/// Aggregate counts.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PickupTotals {
    /// Shoot pickups.
    pub count: usize,
    /// Total minutes.
    pub minutes: u32,
    /// P1 count.
    pub p1: usize,
    /// P2 count.
    pub p2: usize,
    /// P1 minutes.
    pub p1_minutes: u32,
    /// P2 minutes.
    pub p2_minutes: u32,
    /// Decision count.
    pub decisions: usize,
    /// Decision minutes if kept.
    pub decision_minutes: u32,
    /// Counts by type.
    pub by_type: BTreeMap<String, usize>,
}

/// The complete pickup synthesis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PickupBuild {
    /// Shoot pickups.
    pub pickups: Vec<Pickup>,
    /// Editorial decisions.
    pub decisions: Vec<Pickup>,
    /// Setup groups.
    pub groups: Vec<PickupGroup>,
    /// Totals.
    pub totals: PickupTotals,
}

/// Setup group for one item.
pub fn setup_for(item: &PickupItem) -> String {
    if item.section == "Stitch Library" {
        return "Stitch sample set".into();
    }
    let setup = match item.id.as_str() {
        "tools.felt-types" => "Felt samples",
        "tools.floss" => "Floss & wax",
        "tools.needles" => "Needles & threaders",
        "tools.cutting" => "Cutting tools",
        "tools.glue" => "Glue",
        "skills.template" => "Templates & freezer paper",
        "skills.construction" => "Construction demo",
        "skills.safety-eyes" | "skills.stuffing" => "Safety eyes & stuffing",
        _ => return item.section.clone(),
    };
    setup.into()
}

/// All pickups for one classified item.
pub fn pickups_for(item: &PickupItem) -> Vec<Pickup> {
    let mut out = Vec::new();
    let reasons = item
        .reasons
        .iter()
        .filter(|reason| !reason.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("; ");
    if let Some(result) = &item.step_result {
        if item.status == "decision" {
            let steps: Vec<&Verdict> = result.dropped.iter().chain(result.missing.iter()).collect();
            let said = result
                .dropped
                .iter()
                .map(|step| step.quote.as_str())
                .find(|quote| !quote.is_empty())
                .map(|quote| trim_quote(&truncate_utf16(quote, 120)));
            out.push(pickup(
                item,
                "decision",
                format!(
                    "Decide whether to keep this topic. If kept, shoot: {}.",
                    step_list(&steps)
                ),
                format!(
                    "The crew decided to drop it on set{}.",
                    said.map(|said| format!(": “{said}”")).unwrap_or_default()
                ),
                0,
                Some(step_minutes(&steps).max(5)),
                Some(step_list(&steps)),
            ));
        } else if item.status == "missing" || item.status == "partial" {
            let steps: Vec<&Verdict> = result.missing.iter().collect();
            let action = if item.status == "missing" {
                format!("Shoot the lesson: {}.", step_list(&steps))
            } else {
                format!(
                    "Shoot only the missing step(s): {}. Everything else is already covered.",
                    step_list(&steps)
                )
            };
            let minutes = if item.status == "missing" {
                step_minutes(&steps).max(10)
            } else {
                step_minutes(&steps)
            };
            let reason = if reasons.is_empty() {
                fallback_reason(&item.status)
            } else {
                reasons.clone()
            };
            out.push(pickup(
                item,
                &item.status,
                action,
                reason,
                minutes,
                None,
                None,
            ));
        } else if item.status == "unusable" {
            out.push(pickup(
                item,
                "unusable",
                fallback_action(item, "unusable"),
                reasons.clone(),
                12,
                None,
                None,
            ));
        }
        if !result.inserts.is_empty() && item.status != "decision" && item.status != "missing" {
            let steps: Vec<&Verdict> = result.inserts.iter().collect();
            let reason = item
                .insert_reason
                .clone()
                .or_else(|| {
                    steps::catalog()
                        .get(&item.id)
                        .and_then(|spec| spec.insert_reason.clone())
                })
                .unwrap_or_else(|| {
                    "Covered in words; a closer look would make it clearer on screen.".into()
                });
            out.push(pickup(
                item,
                "insert",
                format!("Optional insert: {}.", step_list(&steps)),
                reason,
                3 * steps.len() as u32,
                None,
                None,
            ));
        }
    } else if matches!(
        item.status.as_str(),
        "missing" | "talk-only" | "partial" | "unusable" | "unclear-delivery"
    ) {
        let action = fallback_action(item, &item.status);
        let minutes = match item.status.as_str() {
            "missing" => 20,
            "partial" | "unusable" => 12,
            "talk-only" | "unclear-delivery" => 8,
            _ => 5,
        };
        let reason = if reasons.is_empty() {
            fallback_reason(&item.status)
        } else {
            reasons.clone()
        };
        out.push(pickup(
            item,
            &item.status,
            action,
            reason,
            minutes,
            None,
            None,
        ));
    }
    if let Some(delivery) = &item.delivery
        && delivery.needs_rerecord
        && matches!(item.status.as_str(), "covered" | "partial")
    {
        let lines: Vec<String> = delivery
            .flubs
            .iter()
            .take(3)
            .map(|flub| {
                format!(
                    "\"{}\"",
                    truncate_utf16(flub.quote.as_deref().unwrap_or(""), 80)
                )
            })
            .collect();
        let reason = if lines.is_empty() {
            "The usable take is fluffed.".to_string()
        } else {
            format!("The usable take is fluffed: {}.", lines.join(" · "))
        };
        out.push(pickup(
            item,
            "rerecord",
            fallback_action(item, "rerecord"),
            reason,
            3,
            None,
            None,
        ));
    }
    out
}

/// Synthesize the full pickup list, grouped by setup.
pub fn build_pickups(
    items: &BTreeMap<String, PickupItem>,
    evidence_prefix: Option<&str>,
) -> PickupBuild {
    let mut all: Vec<Pickup> = items.values().flat_map(pickups_for).collect();
    for pickup in &mut all {
        pickup.sheet = evidence_prefix
            .filter(|prefix| !prefix.is_empty())
            .map(|prefix| format!("{prefix}/{}/sheet.jpg", pickup.item_id));
    }
    let decisions: Vec<Pickup> = all
        .iter()
        .filter(|pickup| pickup.kind == "decision")
        .cloned()
        .collect();
    let mut pickups: Vec<Pickup> = all
        .iter()
        .filter(|pickup| pickup.kind != "decision")
        .cloned()
        .collect();
    pickups.sort_by(|a, b| {
        let ia = SETUP_ORDER
            .iter()
            .position(|setup| *setup == a.setup)
            .unwrap_or(99);
        let ib = SETUP_ORDER
            .iter()
            .position(|setup| *setup == b.setup)
            .unwrap_or(99);
        ia.cmp(&ib)
            .then_with(|| shoot_cmp(&a.priority, &b.priority))
            .then_with(|| shoot_cmp(&a.item_id, &b.item_id))
            .then_with(|| shoot_cmp(&a.kind, &b.kind))
    });
    let mut groups: Vec<PickupGroup> = Vec::new();
    for pickup in &pickups {
        if let Some(group) = groups.last_mut()
            && group.setup == pickup.setup
        {
            group.pickups.push(pickup.clone());
            continue;
        }
        groups.push(PickupGroup {
            setup: pickup.setup.clone(),
            pickups: vec![pickup.clone()],
            minutes: 0,
            p1: 0,
        });
    }
    for group in &mut groups {
        group.minutes = group.pickups.iter().map(|pickup| pickup.minutes).sum();
        group.p1 = group
            .pickups
            .iter()
            .filter(|pickup| pickup.priority == "P1")
            .count();
    }
    let p1: Vec<&Pickup> = pickups
        .iter()
        .filter(|pickup| pickup.priority == "P1")
        .collect();
    let p2: Vec<&Pickup> = pickups
        .iter()
        .filter(|pickup| pickup.priority == "P2")
        .collect();
    let mut by_type: BTreeMap<String, usize> = BTreeMap::new();
    for pickup in &all {
        *by_type.entry(pickup.kind.clone()).or_insert(0) += 1;
    }
    let totals = PickupTotals {
        count: pickups.len(),
        minutes: pickups.iter().map(|pickup| pickup.minutes).sum(),
        p1: p1.len(),
        p2: p2.len(),
        p1_minutes: p1.iter().map(|pickup| pickup.minutes).sum(),
        p2_minutes: p2.iter().map(|pickup| pickup.minutes).sum(),
        decisions: decisions.len(),
        decision_minutes: decisions.iter().filter_map(|pickup| pickup.if_kept).sum(),
        by_type,
    };
    PickupBuild {
        pickups,
        decisions,
        groups,
        totals,
    }
}

fn pickup(
    item: &PickupItem,
    kind: &str,
    action: String,
    reason: String,
    minutes: u32,
    if_kept: Option<u32>,
    keep: Option<String>,
) -> Pickup {
    Pickup {
        id: format!("{}.{kind}", item.id),
        item_id: item.id.clone(),
        title: item.title.clone(),
        section: item.section.clone(),
        setup: setup_for(item),
        kind: kind.to_string(),
        label: type_label(kind).to_string(),
        priority: priority(kind).to_string(),
        status: item.status.clone(),
        reason,
        action,
        minutes,
        if_kept,
        keep,
        brief: brief_for(item),
        evidence: evidence_for(item),
        delivery: (kind == "rerecord" || kind == "unclear-delivery")
            .then(|| item.delivery.clone())
            .flatten(),
        sheet: None,
    }
}

fn fallback_reason(status: &str) -> String {
    format!("{}.", type_label(status))
}

fn type_label(kind: &str) -> &'static str {
    match kind {
        "missing" => "Shoot lesson",
        "partial" => "Shoot missing steps",
        "talk-only" => "Demo insert",
        "insert" => "Optional insert",
        "unusable" => "Re-shoot segment",
        "unclear-delivery" => "Re-record lesson",
        "rerecord" => "Re-record narration",
        "decision" => "Decide: drop or shoot",
        _ => "Pickup",
    }
}

fn priority(kind: &str) -> &'static str {
    match kind {
        "insert" | "rerecord" => "P2",
        "decision" => "Decide",
        _ => "P1",
    }
}

fn fallback_action(item: &PickupItem, kind: &str) -> String {
    let expect = if item.expect.is_empty() {
        item.title.trim_end_matches('.')
    } else {
        item.expect.trim_end_matches('.')
    };
    match kind {
        "missing" => format!("Shoot the full lesson: {expect}."),
        "talk-only" => format!("Shoot a demonstration insert: {expect}."),
        "partial" => format!("Shoot the missing step(s): {expect}."),
        "unusable" => format!(
            "Re-shoot the segment on a live camera (CAM 2/3 for work, CAM 1 for the face): {expect}."
        ),
        "unclear-delivery" => format!("Re-record the lesson clearly: {expect}."),
        "rerecord" => {
            format!("Re-record the narration clearly; keep the existing visuals: {expect}.")
        }
        _ => expect.to_string(),
    }
}

fn step_minutes(steps: &[&Verdict]) -> u32 {
    steps
        .iter()
        .map(|step| match step.need {
            Need::Shown => STEP_MIN_SHOWN,
            Need::Explained => STEP_MIN_EXPLAINED,
        })
        .sum()
}

fn step_list(steps: &[&Verdict]) -> String {
    steps
        .iter()
        .map(|step| {
            if step.status == StepStatus::Explained && step.need == Need::Shown {
                format!("{} (explained, not shown)", step.label)
            } else {
                step.label.clone()
            }
        })
        .collect::<Vec<_>>()
        .join("; ")
}

fn brief_for(item: &PickupItem) -> Option<Vec<String>> {
    let brief = item.brief.clone().or_else(|| {
        steps::catalog()
            .get(&item.id)
            .map(|spec| spec.brief.clone())
    })?;
    (!brief.is_empty()).then_some(brief)
}

fn evidence_for(item: &PickupItem) -> Vec<PickupEvidence> {
    let mut evidence: Vec<PickupEvidence> = item
        .step_result
        .as_ref()
        .map(|result| {
            result
                .evidence
                .iter()
                .map(|step| PickupEvidence {
                    shoot: step.shoot.clone(),
                    start: step.start,
                    end: step.end,
                    quote: Some(step.quote.clone()),
                    kind: Some(step.status.as_str().to_string()),
                    step: Some(step.label.clone()),
                })
                .collect()
        })
        .unwrap_or_default();
    let mut hits = item.hits.clone();
    hits.sort_by(|a, b| {
        hit_rank(b)
            .total_cmp(&hit_rank(a))
            .then_with(|| a.start.total_cmp(&b.start))
    });
    evidence.extend(hits.into_iter().map(|hit| PickupEvidence {
        shoot: Some(hit.shoot),
        start: Some(hit.start),
        end: hit.end,
        quote: hit.quote,
        kind: hit.kind,
        step: None,
    }));
    evidence.truncate(3);
    evidence
}

fn hit_rank(hit: &Hit) -> f64 {
    let kind = match hit.kind.as_deref() {
        Some("demo") => 4.0,
        Some("teach") => 3.0,
        Some("mention") => 2.0,
        Some("flub") => 1.0,
        Some("pickup-signal") => 0.0,
        _ => 1.0,
    };
    kind * 100.0
        + hit
            .confidence
            .filter(|confidence| confidence.is_finite())
            .unwrap_or(0.0)
}

fn truncate_utf16(text: &str, max: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|character| {
            let width = character.len_utf16();
            if used + width > max {
                return false;
            }
            used += width;
            true
        })
        .collect()
}

fn trim_quote(text: &str) -> String {
    text.trim_end_matches(|character: char| {
        character.is_whitespace() || matches!(character, '.' | ',' | ';' | ':' | '!')
    })
    .to_string()
}

#[cfg(test)]
#[path = "pickups_tests.rs"]
mod tests;
