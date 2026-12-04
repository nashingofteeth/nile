//! Markdown rendering for the pickup-day sheet.
//!
//! The deterministic coverage and pickup data is rendered here; the model never
//! writes the document. Only unresolved steps are named, and every pickup is
//! grouped by the setup it needs.

use crate::pickups::{PickupBuild, PickupItem, build_pickups};
use crate::verdicts::{StepStatus, step_met};

/// Default directory for contact sheets in the pickup sheet.
pub const DEFAULT_EVIDENCE_PREFIX: &str = "evidence";

const STATUS_LABEL: &[(&str, &str)] = &[
    ("covered", "Covered"),
    ("partial", "Partial"),
    ("talk-only", "Talk only"),
    ("unusable", "Unusable"),
    ("unclear-delivery", "Unclear delivery"),
    ("missing", "Missing"),
    ("decision", "Decision"),
];

/// Steps cell: only what is missing. `✓ all steps` when nothing is.
pub fn steps_cell(item: &PickupItem) -> String {
    if item.steps.is_empty() {
        return "—".into();
    }
    let required: Vec<&crate::verdicts::Verdict> =
        item.steps.iter().filter(|step| !step.optional).collect();
    let gaps: Vec<&&crate::verdicts::Verdict> =
        required.iter().filter(|step| !step_met(step)).collect();
    if gaps.is_empty() {
        return "✓ all steps".into();
    }
    let mut marks: Vec<String> = gaps
        .iter()
        .filter(|step| step.status == StepStatus::Dropped)
        .map(|step| format!("✂ {}", step.label))
        .collect();
    marks.extend(
        gaps.iter()
            .filter(|step| step.status != StepStatus::Dropped)
            .map(|step| match step.status {
                StepStatus::Explained => format!("✗ {} (explained, not shown)", step.label),
                StepStatus::Deferred => format!("↗ {}", step.label),
                StepStatus::Shown => format!("✓ {}", step.label),
                StepStatus::Absent => format!("✗ {}", step.label),
                StepStatus::Dropped => String::new(),
            }),
    );
    marks.join(" · ")
}

/// What the picture check can honestly say, plus the sheet link.
pub fn picture_cell(item: &PickupItem, sheet: Option<&str>) -> String {
    let sheet = sheet
        .map(|sheet| format!(" · [sheet]({sheet})"))
        .unwrap_or_default();
    if item.visual_stale {
        return format!("stale — re-run verify{sheet}");
    }
    let Some(visual) = &item.visual else {
        return format!("—{sheet}");
    };
    let Some(verdict) = visual
        .verdict
        .as_deref()
        .filter(|verdict| !verdict.is_empty())
    else {
        return format!("—{sheet}");
    };
    let label = match verdict {
        "live" => "live",
        "static" => "frozen?",
        "unusable" => "black",
        "unknown" => "n/a",
        other => other,
    };
    format!("{label}{sheet}")
}

/// Render the standalone pickup-day sheet.
pub fn render_pickup_list(items: &std::collections::BTreeMap<String, PickupItem>) -> String {
    render_pickup_build(&build_pickups(items, Some(DEFAULT_EVIDENCE_PREFIX)))
}

/// Render a prebuilt pickup synthesis.
pub fn render_pickup_build(built: &PickupBuild) -> String {
    let mut lines = Vec::new();
    lines.push("# Felt Foundations — pickup shoot list".into());
    lines.push(String::new());
    lines.push(format!(
        "Total: **{} pickup(s), ~{} min** — P1 ~{} min, optional P2 ~{} min.",
        built.totals.count, built.totals.minutes, built.totals.p1_minutes, built.totals.p2_minutes
    ));
    lines.push(String::new());
    lines.push("Shoot on the existing 3-cam setup: CAM 1 (face/wide), CAM 2/3 (overhead work), MIC 1. Match the original table, backdrop, wardrobe and lighting; reference frames are linked below.".into());
    lines.push(String::new());
    if !built.decisions.is_empty() {
        lines.push("## Decide first".into());
        lines.push(String::new());
        for decision in &built.decisions {
            lines.push(format!(
                "- [ ] **{}** — keep or drop? {} If kept (~{} min), shoot: {}.",
                decision.title,
                quote(&decision.reason, 160),
                decision.if_kept.unwrap_or(0),
                quote(decision.keep.as_deref().unwrap_or(&decision.action), 160)
            ));
        }
        lines.push(String::new());
    }
    lines.push("## Batch order".into());
    lines.push(String::new());
    for group in &built.groups {
        lines.push(format!(
            "- {} — {} item(s), ~{} min",
            group.setup,
            group.pickups.len(),
            group.minutes
        ));
    }
    lines.push(String::new());
    lines.push("## Shot list".into());
    lines.push(String::new());
    for group in &built.groups {
        lines.push(format!("### {} ({} min)", group.setup, group.minutes));
        lines.push(String::new());
        for pickup in &group.pickups {
            lines.push(format!(
                "- [ ] **{} · {} — {}** ({} min)",
                pickup.priority, pickup.label, pickup.title, pickup.minutes
            ));
            lines.push(format!("  - {}", pickup.action));
            if let Some(brief) = &pickup.brief
                && !brief.is_empty()
            {
                lines.push("  - shoot:".into());
                for line in brief {
                    lines.push(format!("    - {line}"));
                }
            }
            lines.push(format!("  - why: {}", quote(&pickup.reason, 180)));
            if let Some(sheet) = &pickup.sheet {
                lines.push(format!("  - match: [reference sheet]({sheet})"));
            }
            if !pickup.evidence.is_empty() {
                lines.push(format!(
                    "  - existing reference: {}",
                    pickup
                        .evidence
                        .iter()
                        .map(|evidence| format!(
                            "{} @ {}",
                            evidence.shoot.as_deref().unwrap_or("?"),
                            fmt_clock(evidence.start)
                        ))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if let Some(delivery) = &pickup.delivery {
                let mut said: Vec<(Option<f64>, &str)> = delivery
                    .flubs
                    .iter()
                    .map(|flub| (flub.start, flub.quote.as_deref().unwrap_or("")))
                    .chain(
                        delivery
                            .unclear_teach
                            .iter()
                            .map(|teach| (teach.start, teach.quote.as_deref().unwrap_or(""))),
                    )
                    .take(4)
                    .collect();
                for (start, quote_text) in said.drain(..) {
                    lines.push(format!(
                        "    - re-record line at `{}`: “{}”",
                        fmt_clock(start),
                        quote(quote_text, 120)
                    ));
                }
            }
        }
        lines.push(String::new());
    }
    lines.push("## Capture notes".into());
    lines.push(String::new());
    lines.push(
        "- ISO recording, 1920×1080, 24 fps, one file per camera; keep every take until reviewed."
            .into(),
    );
    lines.push("- CAM 1: presenter at the existing mark; CAM 2: overhead table; CAM 3: close-up hands/work.".into());
    lines.push("- MIC 1: 48 kHz; the originals clipped only on knocks — still check peaks after each take.".into());
    lines.push("- Slate/name takes as `<media prefix> PICKUP <item id> <take>` so they drop into the same folder scheme.".into());
    lines.push("- For an insert, shoot it silent or with one line of narration; it is cut into the existing lesson.".into());
    lines.push(String::new());
    lines.join("\n")
}

/// Status label for reports.
pub fn status_label(status: &str) -> &str {
    STATUS_LABEL
        .iter()
        .find(|(key, _)| *key == status)
        .map(|(_, label)| *label)
        .unwrap_or(status)
}

fn fmt_clock(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|value| value.is_finite()) else {
        return "?".into();
    };
    let seconds = seconds.max(0.0).round() as u64;
    format!(
        "{:02}:{:02}:{:02}",
        seconds / 3600,
        (seconds % 3600) / 60,
        seconds % 60
    )
}

fn quote(text: &str, max: usize) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if collapsed.encode_utf16().count() <= max {
        return collapsed;
    }
    let mut used = 0;
    let mut out = String::new();
    for character in collapsed.chars() {
        let width = character.len_utf16();
        if used + width > max.saturating_sub(1) {
            break;
        }
        out.push(character);
        used += width;
    }
    out.push('…');
    out
}

#[cfg(test)]
#[path = "report_tests.rs"]
mod tests;
