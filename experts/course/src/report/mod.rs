//! Markdown rendering for the pickup-day sheet.
//!
//! The deterministic coverage and pickup data is rendered here; the model never
//! writes the document. Only unresolved steps are named, and every pickup is
//! grouped by the setup it needs.

pub(crate) mod note;
pub(crate) mod pickups;

use serde::Deserialize;

use self::pickups::{PickupBuild, PickupItem, build_pickups};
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

/// A source shoot as needed by the materials report.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceShoot {
    /// Shoot/group id.
    #[serde(default)]
    pub shoot: String,
    /// Camera groups.
    #[serde(default)]
    pub cameras: Vec<SourceCamera>,
    /// Mic groups.
    #[serde(default)]
    pub mics: Vec<SourceMic>,
    /// MIC↔CAM sync.
    #[serde(default)]
    pub sync: SourceSync,
}

/// One camera group.
#[derive(Debug, Clone, Deserialize)]
pub struct SourceCamera {
    /// Camera number.
    #[serde(default)]
    pub number: u32,
    /// Group duration.
    #[serde(with = "nle_core::time::rational_ser")]
    pub duration: nle_core::Seconds,
    /// `live`, `dead`, `mixed` or `unknown`.
    #[serde(default)]
    pub liveness: String,
}

/// One mic group.
#[derive(Debug, Clone, Deserialize)]
pub struct SourceMic {
    /// Mic number.
    #[serde(default)]
    pub number: u32,
    /// Audio health.
    #[serde(default)]
    pub health: Option<SourceHealth>,
}

/// Audio health as read from the inventory.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceHealth {
    /// `healthy`, `hot`, `clipped`, `silent` or `unknown`.
    #[serde(default)]
    pub status: String,
}

/// The switcher summary.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceSwitcher {
    /// Program cuts.
    #[serde(default)]
    pub cut_count: u64,
    /// Logged duration.
    #[serde(default, with = "nle_core::time::rational_ser")]
    pub duration: nle_core::Seconds,
}

/// MIC↔CAM sync observation.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceSync {
    /// Whether the clocks line up.
    #[serde(default)]
    pub aligned: bool,
    /// Human note.
    #[serde(default)]
    pub note: String,
}

/// The source-material view of `course inventory` output.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SourceInventory {
    /// Shoots in inventory order.
    #[serde(default)]
    pub shoots: Vec<SourceShoot>,
    /// Optional switcher-log summary.
    #[serde(default)]
    pub switcher: Option<SourceSwitcher>,
}

impl SourceInventory {
    /// Short `S1` labels in inventory order.
    pub fn short_names(&self) -> std::collections::BTreeMap<String, String> {
        self.shoots
            .iter()
            .enumerate()
            .map(|(index, shoot)| (shoot.shoot.clone(), format!("S{}", index + 1)))
            .collect()
    }

    /// The longest camera end for one shoot.
    pub fn duration(&self, shoot: &SourceShoot) -> f64 {
        shoot
            .cameras
            .iter()
            .map(|camera| nle_core::secs_f64(&camera.duration))
            .fold(0.0, f64::max)
    }

    /// Live camera numbers for one shoot.
    pub fn live_cams(&self, shoot: &SourceShoot) -> Vec<u32> {
        shoot
            .cameras
            .iter()
            .filter(|camera| camera.liveness == "live")
            .map(|camera| camera.number)
            .collect()
    }
}

/// Render the inventory-aware material review and pickup plan.
pub fn render_materials_doc(
    inventory: Option<&SourceInventory>,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    verify: &std::collections::BTreeMap<String, Option<String>>,
    audio: &std::collections::BTreeMap<String, crate::audio::CoverageAudio>,
    evidence_prefix: Option<&str>,
    generated_at: &str,
) -> String {
    let built = build_pickups(
        coverage,
        Some(evidence_prefix.unwrap_or(DEFAULT_EVIDENCE_PREFIX)),
    );
    let mut lines = Vec::new();
    lines.push("# Felt Foundations — material review & pickup plan".into());
    lines.push(String::new());
    lines.push(format!("Generated {generated_at}"));
    lines.push(String::new());

    let counts = count_statuses(coverage);
    let total = coverage.len();
    let covered = counts.get("covered").copied().unwrap_or(0);
    let rest = counts
        .iter()
        .filter(|(status, _)| status.as_str() != "covered")
        .map(|(status, count)| format!("{count} {}", status_label(status).to_lowercase()))
        .collect::<Vec<_>>()
        .join(", ");
    lines.push("## Summary".into());
    lines.push(String::new());
    lines.push(format!(
        "- **{covered} of {total} outline items are covered.**{}",
        if rest.is_empty() {
            String::new()
        } else {
            format!(" {rest}.")
        }
    ));
    let p1_groups = built
        .groups
        .iter()
        .filter(|group| group.p1 > 0)
        .map(|group| {
            let minutes: u32 = group
                .pickups
                .iter()
                .filter(|pickup| pickup.priority == "P1")
                .map(|pickup| pickup.minutes)
                .sum();
            format!("{} ({minutes} min)", group.setup.to_lowercase())
        })
        .collect::<Vec<_>>();
    lines.push(format!(
        "- **Shoot {} min:** {}.{}",
        built.totals.p1_minutes,
        if p1_groups.is_empty() {
            "nothing".to_string()
        } else {
            p1_groups.join(", ")
        },
        if built.totals.p2 > 0 {
            format!(
                " Optional inserts: {} (~{} min).",
                built.totals.p2, built.totals.p2_minutes
            )
        } else {
            String::new()
        }
    ));
    if !built.decisions.is_empty() {
        lines.push(format!(
            "- **Decide first:** {} — the crew dropped {} on set; ~{} min if kept.",
            built
                .decisions
                .iter()
                .map(|decision| format!("**{}**", decision.title))
                .collect::<Vec<_>>()
                .join(", "),
            if built.decisions.len() == 1 {
                "it"
            } else {
                "them"
            },
            built.totals.decision_minutes
        ));
    }
    let rerecords = coverage
        .values()
        .filter(|item| {
            item.delivery
                .as_ref()
                .is_some_and(|delivery| delivery.needs_rerecord)
        })
        .count();
    lines.push(if rerecords == 0 {
        "- **No re-records.** Every usable take is clearly delivered.".into()
    } else {
        format!("- **{rerecords} item(s) need a narration re-record** (see Delivery).")
    });
    let stale = coverage.values().filter(|item| item.visual_stale).count();
    if stale > 0 {
        lines.push(format!(
            "- ⚠ {stale} contact sheet(s) are stale — re-run the visual check (`course verify-plan`)."
        ));
    }
    lines.push(String::new());

    let short = inventory
        .map(SourceInventory::short_names)
        .unwrap_or_default();
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
    if let Some(inventory) = inventory {
        lines.push("## Source Material".into());
        lines.push(String::new());
        lines.push("| Shoot | Duration | Live cams | Mic | MIC↔CAM sync |".into());
        lines.push("|---|---|---|---|---|".into());
        for shoot in &inventory.shoots {
            let live = inventory.live_cams(shoot);
            let mic = shoot
                .mics
                .first()
                .map(|mic| {
                    if let Some(audio) = audio.get(&shoot.shoot) {
                        let mut text = format!("MIC {} — {}s clip", mic.number, audio.seconds);
                        if audio.in_takes > 0 {
                            text.push_str(&format!(" ({} in take)", audio.in_takes));
                        }
                        return text;
                    }
                    let status = mic
                        .health
                        .as_ref()
                        .map(|health| health.status.as_str())
                        .unwrap_or("unknown");
                    if matches!(status, "clipped" | "hot" | "silent") {
                        format!("MIC {} ({status})", mic.number)
                    } else {
                        format!("MIC {}", mic.number)
                    }
                })
                .unwrap_or_else(|| "none".into());
            let sync = if shoot.sync.aligned {
                "aligned".into()
            } else if shoot.sync.note.is_empty() {
                "—".into()
            } else {
                quote(&shoot.sync.note, 40)
            };
            lines.push(format!(
                "| {} | {} | {} | {mic} | {} |",
                short_name(&shoot.shoot),
                fmt_clock(Some(inventory.duration(shoot))),
                if live.is_empty() {
                    "none".into()
                } else {
                    live.iter()
                        .map(|camera| format!("CAM{camera}"))
                        .collect::<Vec<_>>()
                        .join(" ")
                },
                cell(&sync)
            ));
        }
        lines.push(String::new());
        if !short.is_empty() {
            lines.push(format!(
                "Short names: {}.",
                short
                    .iter()
                    .map(|(shoot, label)| format!("{label} = `{shoot}`"))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ));
        }
        let program: f64 = inventory
            .shoots
            .iter()
            .fold(0.0, |sum, shoot| sum + inventory.duration(shoot));
        let cam_hours: f64 = inventory.shoots.iter().fold(0.0, |sum, shoot| {
            sum + inventory.duration(shoot) * inventory.live_cams(shoot).len() as f64
        });
        lines.push(format!(
            "- {:.2} h recorded across {} shoot(s), ~{:.1} h of live camera.",
            program / 3600.0,
            inventory.shoots.len(),
            cam_hours / 3600.0
        ));
        if let Some(switcher) = &inventory.switcher {
            lines.push(format!(
                "- Switcher log: {} cut(s) across {}.",
                switcher.cut_count,
                fmt_clock(Some(nle_core::secs_f64(&switcher.duration)))
            ));
        }
        let audio_total: u32 = inventory
            .shoots
            .iter()
            .filter_map(|shoot| audio.get(&shoot.shoot))
            .map(|entry| entry.seconds)
            .sum();
        if inventory
            .shoots
            .iter()
            .any(|shoot| audio.contains_key(&shoot.shoot))
        {
            let mut in_take = Vec::new();
            // Inventory order, so the summary matches the source table.
            for shoot in &inventory.shoots {
                let Some(entry) = audio.get(&shoot.shoot) else {
                    continue;
                };
                for event in &entry.in_take_events {
                    let title = event.take.title.as_deref().unwrap_or("?");
                    in_take.push(format!(
                        "{} {} ({title})",
                        short_name(&shoot.shoot),
                        fmt_clock(Some(event.start))
                    ));
                }
            }
            if in_take.is_empty() {
                lines.push(format!(
                    "- MIC 1 clips {audio_total} s in total, none inside a lesson take."
                ));
            } else {
                // clipgen labels the in-take event count as seconds; match it.
                lines.push(format!(
                    "- MIC 1 clips {audio_total} s in total; {} s inside a take: {} — other takes exist, so no re-record is needed.",
                    in_take.len(),
                    in_take.join(", ")
                ));
            }
        }
        lines.push(String::new());

        lines.push("## What Each Shoot Holds".into());
        lines.push(String::new());
        if inventory.shoots.is_empty() {
            lines.push("- none.".into());
        }
        for shoot in &inventory.shoots {
            let mut topics: Vec<(&str, f64)> = coverage
                .values()
                .filter_map(|item| {
                    item.hits
                        .iter()
                        .filter(|hit| hit.shoot == shoot.shoot)
                        .min_by(|a, b| {
                            evidence_rank(b)
                                .total_cmp(&evidence_rank(a))
                                .then_with(|| a.start.total_cmp(&b.start))
                        })
                        .map(|hit| (item.title.as_str(), hit.start))
                })
                .collect();
            topics.sort_by(|a, b| a.1.total_cmp(&b.1));
            if topics.is_empty() {
                lines.push(format!(
                    "- **{}** {} — no lesson topics (intro/outro B-roll only).",
                    short_name(&shoot.shoot),
                    fmt_clock(Some(inventory.duration(shoot)))
                ));
            } else {
                lines.push(format!(
                    "- **{}** {} — {}",
                    short_name(&shoot.shoot),
                    fmt_clock(Some(inventory.duration(shoot))),
                    topics
                        .iter()
                        .map(|(title, start)| format!("{title} {}", fmt_clock(Some(*start))))
                        .collect::<Vec<_>>()
                        .join(" · ")
                ));
            }
        }
        lines.push(String::new());
    }

    lines.push("## Coverage".into());
    lines.push(String::new());
    lines.push("Steps are judged across every take of an item. Only unresolved steps are named; **Picture** is the live-picture check, not craft detail.".into());
    lines.push(String::new());
    lines.push("| Item | Status | Unresolved steps | Best evidence | Picture |".into());
    lines.push("|---|---|---|---|---|".into());
    for item in coverage.values() {
        let evidence = best_evidence(item);
        let evidence_cell = evidence
            .map(|(shoot, start, quote_text)| {
                format!(
                    "{} {} — “{}”",
                    short_name(shoot.as_deref().unwrap_or("?")),
                    fmt_clock(start),
                    quote(&quote_text, 50)
                )
            })
            .unwrap_or_else(|| "—".into());
        lines.push(format!(
            "| **{}** | {} | {} | {} | {} |",
            cell(&item.title),
            status_label(&item.status),
            cell(&steps_cell(item)),
            cell(&evidence_cell),
            cell(&picture_cell(
                item,
                verify.get(&item.id).and_then(|sheet| sheet.as_deref())
            ))
        ));
    }
    lines.push(String::new());

    lines.push("## Pickups".into());
    lines.push(String::new());
    lines.push(format!(
        "{} pickup(s), ~{} min — P1 {} (~{} min), optional P2 {} (~{} min). Times are rough: ~5 min per demonstrated step, ~3 min per narrated step.",
        built.totals.count,
        built.totals.minutes,
        built.totals.p1,
        built.totals.p1_minutes,
        built.totals.p2,
        built.totals.p2_minutes
    ));
    lines.push(String::new());
    if built.groups.is_empty() {
        lines.push("- none.".into());
        lines.push(String::new());
    }
    for group in &built.groups {
        lines.push(format!(
            "### {} — {} pickup(s), ~{} min",
            group.setup,
            group.pickups.len(),
            group.minutes
        ));
        lines.push(String::new());
        for pickup in &group.pickups {
            lines.push(format!(
                "- [ ] **{} · {} — {}** ({} min)",
                pickup.priority, pickup.label, pickup.title, pickup.minutes
            ));
            lines.push(format!("  - do: {}", quote(&pickup.action, 240)));
            if let Some(brief) = &pickup.brief {
                lines.push("  - shoot:".into());
                for line in brief {
                    lines.push(format!("    - {line}"));
                }
            }
            lines.push(format!("  - why: {}", quote(&pickup.reason, 180)));
            if !pickup.evidence.is_empty() {
                lines.push(format!(
                    "  - exists: {}",
                    pickup
                        .evidence
                        .iter()
                        .map(|evidence| format!(
                            "{} {}",
                            short_name(evidence.shoot.as_deref().unwrap_or("?")),
                            fmt_clock(evidence.start)
                        ))
                        .collect::<Vec<_>>()
                        .join(" · ")
                ));
            }
            if let Some(sheet) = &pickup.sheet {
                lines.push(format!("  - sheet: [reference]({sheet})"));
            }
        }
        lines.push(String::new());
    }

    lines.push("## Decisions".into());
    lines.push(String::new());
    if built.decisions.is_empty() {
        lines.push("- none.".into());
    }
    for decision in &built.decisions {
        lines.push(format!(
            "- **{}** — {}",
            decision.title,
            quote(&decision.reason, 200)
        ));
        lines.push(format!(
            "  - if kept (~{} min): {}",
            decision.if_kept.unwrap_or(0),
            quote(decision.keep.as_deref().unwrap_or(&decision.action), 200)
        ));
        if !decision.evidence.is_empty() {
            lines.push(format!(
                "  - exists: {}",
                decision
                    .evidence
                    .iter()
                    .map(|evidence| format!(
                        "{} {}",
                        short_name(evidence.shoot.as_deref().unwrap_or("?")),
                        fmt_clock(evidence.start)
                    ))
                    .collect::<Vec<_>>()
                    .join(" · ")
            ));
        }
    }
    lines.push(String::new());

    lines.push("## Delivery".into());
    lines.push(String::new());
    let rerecord_items: Vec<&PickupItem> = coverage
        .values()
        .filter(|item| {
            item.delivery
                .as_ref()
                .is_some_and(|delivery| delivery.needs_rerecord)
        })
        .collect();
    if rerecord_items.is_empty() {
        lines.push("No re-records. Flubs and retakes all sit on discarded takes.".into());
        lines.push(String::new());
    } else {
        for item in rerecord_items {
            lines.push(format!(
                "### {} ({})",
                item.title,
                status_label(&item.status)
            ));
            lines.push(String::new());
            if let Some(delivery) = &item.delivery {
                for flub in &delivery.flubs {
                    lines.push(format!(
                        "- {} {} “{}”{}",
                        short_name(flub.shoot.as_deref().unwrap_or("?")),
                        fmt_clock(flub.start),
                        quote(flub.quote.as_deref().unwrap_or(""), 140),
                        flub.note
                            .as_deref()
                            .filter(|note| !note.is_empty())
                            .map(|note| format!(" — {}", quote(note, 100)))
                            .unwrap_or_default()
                    ));
                }
                for teach in &delivery.unclear_teach {
                    lines.push(format!(
                        "- {} {} unclear take — “{}”",
                        short_name(teach.shoot.as_deref().unwrap_or("?")),
                        fmt_clock(teach.start),
                        quote(teach.quote.as_deref().unwrap_or(""), 140)
                    ));
                }
            }
            lines.push(String::new());
        }
    }

    lines.push("## Limits".into());
    lines.push(String::new());
    lines.push("- Step verdicts come from the transcript: a silent action is only found if it is named nearby. Every verdict cites a quote checked against the transcript; ungrounded claims were downgraded to \"not covered\".".into());
    lines.push("- The picture check proves the cameras were live, not that the right detail is in frame: check the contact sheets before the shoot.".into());
    lines.push("- Times are rough planning numbers.".into());
    lines.push(String::new());
    lines.join("\n")
}

fn count_statuses(
    coverage: &std::collections::BTreeMap<String, PickupItem>,
) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for item in coverage.values() {
        *counts.entry(item.status.clone()).or_insert(0) += 1;
    }
    counts
}

fn best_evidence(item: &PickupItem) -> Option<(Option<String>, Option<f64>, String)> {
    if let Some(result) = &item.step_result
        && let Some(step) = result
            .evidence
            .iter()
            .find(|step| step.status == crate::verdicts::StepStatus::Shown)
            .or_else(|| result.evidence.first())
    {
        return Some((step.shoot.clone(), step.start, step.quote.clone()));
    }
    let mut hits = item.hits.clone();
    hits.sort_by(|a, b| {
        evidence_rank(b)
            .total_cmp(&evidence_rank(a))
            .then_with(|| a.start.total_cmp(&b.start))
    });
    hits.first().map(|hit| {
        (
            Some(hit.shoot.clone()),
            Some(hit.start),
            hit.quote.clone().unwrap_or_default(),
        )
    })
}

fn evidence_rank(hit: &crate::excerpts::Hit) -> f64 {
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

fn cell(text: &str) -> String {
    text.replace('|', "\\|").replace('\n', " ")
}
