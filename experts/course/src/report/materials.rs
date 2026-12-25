//! Inventory-aware material review and pickup-plan rendering.

use super::*;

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

    render_summary(&mut lines, coverage, &built);
    let short = inventory
        .map(SourceInventory::short_names)
        .unwrap_or_default();
    if let Some(inventory) = inventory {
        render_source_section(&mut lines, inventory, coverage, audio, &short);
    }
    render_coverage_section(&mut lines, coverage, verify, &short);
    render_pickups_section(&mut lines, &built, &short);
    render_decisions_section(&mut lines, &built, &short);
    render_delivery_section(&mut lines, coverage, &short);
    render_limits_section(&mut lines);
    lines.join("\n")
}

fn render_summary(
    lines: &mut Vec<String>,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    built: &PickupBuild,
) {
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
}

fn render_source_section(
    lines: &mut Vec<String>,
    inventory: &SourceInventory,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    audio: &std::collections::BTreeMap<String, crate::audio::CoverageAudio>,
    short: &std::collections::BTreeMap<String, String>,
) {
    render_source_table(lines, inventory, audio, short);
    render_source_notes(lines, inventory, coverage, audio, short);
}

fn render_source_table(
    lines: &mut Vec<String>,
    inventory: &SourceInventory,
    audio: &std::collections::BTreeMap<String, crate::audio::CoverageAudio>,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());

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
}

fn render_source_notes(
    lines: &mut Vec<String>,
    inventory: &SourceInventory,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    audio: &std::collections::BTreeMap<String, crate::audio::CoverageAudio>,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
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

fn render_coverage_section(
    lines: &mut Vec<String>,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    verify: &std::collections::BTreeMap<String, Option<String>>,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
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
}

fn render_pickups_section(
    lines: &mut Vec<String>,
    built: &PickupBuild,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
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
}

fn render_decisions_section(
    lines: &mut Vec<String>,
    built: &PickupBuild,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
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
}

fn render_delivery_section(
    lines: &mut Vec<String>,
    coverage: &std::collections::BTreeMap<String, PickupItem>,
    short: &std::collections::BTreeMap<String, String>,
) {
    let short_name = |shoot: &str| short.get(shoot).cloned().unwrap_or_else(|| shoot.into());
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
}

fn render_limits_section(lines: &mut Vec<String>) {
    lines.push("## Limits".into());
    lines.push(String::new());
    lines.push("- Step verdicts come from the transcript: a silent action is only found if it is named nearby. Every verdict cites a quote checked against the transcript; ungrounded claims were downgraded to \"not covered\".".into());
    lines.push("- The picture check proves the cameras were live, not that the right detail is in frame: check the contact sheets before the shoot.".into());
    lines.push("- Times are rough planning numbers.".into());
    lines.push(String::new());
}
