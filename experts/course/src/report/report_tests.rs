use super::*;
use crate::classify::{Delivery, Visual};
use crate::pickups::pickups_for;
use crate::steps::Need;
use crate::verdicts::{Verdict, classify_steps};

fn verdict(step: &str, status: StepStatus) -> Verdict {
    Verdict {
        step: step.into(),
        label: step.into(),
        need: Need::Shown,
        optional: false,
        status,
        shoot: Some("s1".into()),
        start: Some(100.0),
        end: Some(110.0),
        quote: format!("quote {step}"),
        note: String::new(),
        assessed: true,
        ungrounded: false,
        claimed: None,
    }
}

fn item(status: &str, steps: Vec<Verdict>) -> PickupItem {
    let result = classify_steps(&steps);
    PickupItem {
        id: "tools.cutting".into(),
        title: "Cutting felt".into(),
        section: "Tools & Materials".into(),
        expect: "cut felt".into(),
        status: status.into(),
        reasons: result.reasons.clone(),
        steps,
        step_result: Some(result),
        delivery: Some(Delivery::default()),
        ..PickupItem::default()
    }
}

#[test]
fn steps_cell_names_only_the_gaps() {
    assert_eq!(
        steps_cell(&item(
            "covered",
            vec![verdict("scissors", StepStatus::Shown)]
        )),
        "✓ all steps"
    );
    assert_eq!(
        steps_cell(&item(
            "partial",
            vec![
                verdict("scissors", StepStatus::Shown),
                verdict("pinking", StepStatus::Absent)
            ]
        )),
        "✗ pinking"
    );
    assert_eq!(
        steps_cell(&item(
            "partial",
            vec![verdict("layers", StepStatus::Explained)]
        )),
        "✗ layers (explained, not shown)"
    );
    assert_eq!(
        steps_cell(&item(
            "decision",
            vec![verdict("stem", StepStatus::Dropped)]
        )),
        "✂ stem"
    );
    assert_eq!(steps_cell(&item("covered", Vec::new())), "—");
}

#[test]
fn picture_cell_reports_live_stale_and_the_sheet() {
    let mut live = item("covered", vec![verdict("scissors", StepStatus::Shown)]);
    live.visual = Some(Visual {
        verdict: Some("live".into()),
        ..Visual::default()
    });
    assert_eq!(
        picture_cell(&live, Some("evidence/x/sheet.jpg")),
        "live · [sheet](evidence/x/sheet.jpg)"
    );
    let mut stale = live.clone();
    stale.visual_stale = true;
    assert_eq!(picture_cell(&stale, None), "stale — re-run verify");
    let mut black = live;
    black.visual = Some(Visual {
        verdict: Some("unusable".into()),
        ..Visual::default()
    });
    assert_eq!(picture_cell(&black, None), "black");
    assert_eq!(picture_cell(&item("covered", Vec::new()), None), "—");
}

#[test]
fn the_pickup_sheet_groups_the_list_and_lists_decisions_first() {
    let mut cut = item(
        "partial",
        vec![
            verdict("scissors", StepStatus::Shown),
            verdict("pinking", StepStatus::Absent),
        ],
    );
    cut.hits = vec![crate::excerpts::Hit {
        shoot: "s1".into(),
        start: 100.0,
        quote: Some("cut the felt".into()),
        kind: Some("teach".into()),
        confidence: Some(0.9),
        ..crate::excerpts::Hit::default()
    }];
    let mut stem = item("decision", vec![verdict("stem", StepStatus::Dropped)]);
    stem.id = "stitch.stem".into();
    stem.title = "Stem stitch".into();
    stem.section = "Stitch Library".into();
    stem.step_result.as_mut().expect("steps").dropped[0].quote = "I might cut this one".into();
    let items = std::collections::BTreeMap::from([("cut".into(), cut), ("stem".into(), stem)]);
    let build = crate::pickups::build_pickups(&items, Some("evidence"));
    let markdown = render_pickup_build(&build);
    assert!(markdown.starts_with("# Felt Foundations — pickup shoot list"));
    assert!(markdown.contains("Total: **1 pickup(s), ~5 min** — P1 ~5 min, optional P2 ~0 min."));
    assert!(markdown.contains("## Decide first"));
    assert!(markdown.contains("**Stem stitch** — keep or drop? The crew decided to drop it on set: “I might cut this one”."));
    assert!(markdown.contains("## Batch order"));
    assert!(markdown.contains("- Cutting tools — 1 item(s), ~5 min"));
    assert!(markdown.contains("### Cutting tools (5 min)"));
    assert!(markdown.contains("- [ ] **P1 · Shoot missing steps — Cutting felt** (5 min)"));
    assert!(markdown.contains(
        "  - Shoot only the missing step(s): pinking. Everything else is already covered."
    ));
    assert!(markdown.contains("  - existing reference: s1 @ 00:01:40"));
    assert!(markdown.contains("## Capture notes"));
}

#[test]
fn a_catalog_brief_is_rendered_under_the_pickup() {
    let mut item = item("partial", vec![verdict("order", StepStatus::Absent)]);
    item.id = "skills.construction".into();
    item.title = "Construction basics".into();
    item.section = "Skills".into();
    item.steps[0].need = Need::Explained;
    let items = std::collections::BTreeMap::from([("construction".into(), item)]);
    let markdown = render_pickup_list(&items);
    assert!(
        markdown.contains("  - shoot:\n    - Work from pieces that are already cut"),
        "{markdown}"
    );
    assert!(pickups_for(&items["construction"])[0].brief.is_some());
}

#[test]
fn steps_cell_lists_dropped_steps_first() {
    let mixed = item(
        "partial",
        vec![
            verdict("a", StepStatus::Absent),
            verdict("b", StepStatus::Dropped),
        ],
    );
    assert_eq!(steps_cell(&mixed), "✂ b · ✗ a");
}

#[test]
fn steps_cell_ignores_optional_steps() {
    let mut optional = verdict("maybe", StepStatus::Absent);
    optional.optional = true;
    let optional_only = item("covered", vec![optional]);
    assert_eq!(steps_cell(&optional_only), "✓ all steps");
    let control = item("partial", vec![verdict("required", StepStatus::Absent)]);
    assert_eq!(steps_cell(&control), "✗ required");
}

#[test]
fn picture_cell_treats_an_empty_verdict_as_absent() {
    let mut item = item("covered", vec![verdict("scissors", StepStatus::Shown)]);
    item.visual = Some(Visual {
        verdict: Some(String::new()),
        ..Visual::default()
    });
    assert_eq!(picture_cell(&item, Some("s.jpg")), "— · [sheet](s.jpg)");
}

#[test]
fn status_labels_are_human_readable() {
    assert_eq!(status_label("covered"), "Covered");
    assert_eq!(status_label("talk-only"), "Talk only");
    assert_eq!(status_label("unclear-delivery"), "Unclear delivery");
    assert_eq!(status_label("other"), "other");
}

#[test]
fn render_pickup_list_links_the_default_sheet() {
    let items = std::collections::BTreeMap::from([(
        "cut".into(),
        item("partial", vec![verdict("pinking", StepStatus::Absent)]),
    )]);
    let markdown = render_pickup_list(&items);
    assert!(
        markdown.contains("  - match: [reference sheet](evidence/tools.cutting/sheet.jpg)"),
        "{markdown}"
    );
}

#[test]
fn the_materials_document_combines_sources_coverage_and_pickups() {
    let mut cut = item(
        "partial",
        vec![
            verdict("scissors", StepStatus::Shown),
            verdict("pinking", StepStatus::Absent),
        ],
    );
    cut.title = "Cutting felt".into();
    cut.hits = vec![crate::excerpts::Hit {
        shoot: "s1".into(),
        start: 2700.0,
        quote: Some("these are the scissors".into()),
        kind: Some("teach".into()),
        confidence: Some(0.9),
        ..crate::excerpts::Hit::default()
    }];
    let mut stem = item("decision", vec![verdict("stem", StepStatus::Dropped)]);
    stem.id = "stitch.stem".into();
    stem.title = "Stem stitch".into();
    stem.section = "Stitch Library".into();
    let coverage = std::collections::BTreeMap::from([("cut".into(), cut), ("stem".into(), stem)]);
    let inventory: SourceInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "duration": "2700/1", "liveness": "live"},
                {"number": 2, "duration": "2700/1", "liveness": "live"}
            ],
            "mics": [{"number": 1}],
            "sync": {"aligned": true, "note": ""}
        }]
    }))
    .expect("inventory");
    let verify = std::collections::BTreeMap::from([(
        "tools.cutting".to_string(),
        Some("evidence/cut/sheet.jpg".to_string()),
    )]);
    let markdown = render_materials_doc(
        Some(&inventory),
        &coverage,
        &verify,
        &std::collections::BTreeMap::new(),
        None,
        "2026-11-12T12:00:00Z",
    );
    assert!(markdown.starts_with("# Felt Foundations — material review & pickup plan"));
    assert!(markdown.contains("## Summary"));
    assert!(markdown.contains("0 of 2 outline items are covered"));
    assert!(markdown.contains("## Source Material"));
    assert!(markdown.contains("| S1 | 00:45:00 | CAM1 CAM2 | MIC 1 | aligned |"));
    assert!(markdown.contains("Short names: S1 = `s1`."));
    assert!(markdown.contains("## What Each Shoot Holds"));
    assert!(markdown.contains("Cutting felt 00:45:00"));
    assert!(markdown.contains("| **Cutting felt** | Partial | ✗ pinking | S1 00:01:40 — “quote scissors” | — · [sheet](evidence/cut/sheet.jpg) |"));
    assert!(markdown.contains("## Pickups"));
    assert!(markdown.contains("### Cutting tools — 1 pickup(s), ~5 min"));
    assert!(markdown.contains("- [ ] **P1 · Shoot missing steps — Cutting felt** (5 min)"));
    assert!(markdown.contains("## Decisions"));
    assert!(markdown.contains("**Stem stitch**"));
    assert!(markdown.contains("## Delivery"));
    assert!(markdown.contains("## Limits"));
}

#[test]
fn a_source_inventory_parses_group_durations() {
    let inventory: SourceInventory = serde_json::from_value(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "duration": "100/1", "liveness": "live"},
                {"number": 2, "duration": "150/1", "liveness": "dead"}
            ],
            "mics": [{"number": 1}],
            "sync": {"aligned": false, "note": "drift"}
        }]
    }))
    .expect("inventory");
    assert_eq!(inventory.duration(&inventory.shoots[0]), 150.0);
    assert_eq!(inventory.live_cams(&inventory.shoots[0]), [1]);
    assert_eq!(inventory.short_names()["s1"], "S1");
}

fn inventory(json: serde_json::Value) -> SourceInventory {
    serde_json::from_value(json).expect("inventory")
}

#[test]
fn live_cams_skip_unknown_mixed_and_dead() {
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [
                {"number": 1, "duration": "100/1", "liveness": "live"},
                {"number": 2, "duration": "100/1", "liveness": "unknown"},
                {"number": 3, "duration": "100/1", "liveness": "mixed"},
                {"number": 4, "duration": "100/1", "liveness": "dead"}
            ],
            "mics": [],
            "sync": {"aligned": true}
        }]
    }));
    assert_eq!(inv.live_cams(&inv.shoots[0]), [1]);
}

#[test]
fn a_clipped_mic_and_switcher_are_named_in_the_source_table() {
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "duration": "100/1", "liveness": "live"}],
            "mics": [{"number": 1, "health": {"status": "clipped"}}],
            "sync": {"aligned": true}
        }],
        "switcher": {"cut_count": 3, "duration": "100/1"}
    }));
    let coverage = std::collections::BTreeMap::from([(
        "cut".into(),
        item("partial", vec![verdict("pinking", StepStatus::Absent)]),
    )]);
    let markdown = render_materials_doc(
        Some(&inv),
        &coverage,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(markdown.contains("MIC 1 (clipped)"), "{markdown}");
    assert!(
        markdown.contains("Switcher log: 3 cut(s) across 00:01:40."),
        "{markdown}"
    );
}

#[test]
fn coverage_audio_replaces_the_inventory_mic_health_with_the_clip_count() {
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "duration": "100/1", "liveness": "live"}],
            "mics": [{"number": 1, "health": {"status": "clipped"}}],
            "sync": {"aligned": true}
        }]
    }));
    let events = crate::audio::group_clip_events(&[100.0, 101.0, 200.0], 2.0);
    let takes = [crate::audio::AudioTake {
        item: Some("skills.template".into()),
        title: Some("Template".into()),
        start: 95.0,
        end: 110.0,
    }];
    let in_takes = crate::audio::clip_events_in_takes(&events, &takes, 1.0);
    let audio = std::collections::BTreeMap::from([(
        "s1".into(),
        crate::audio::coverage_audio(&events, &in_takes),
    )]);
    let markdown = render_materials_doc(
        Some(&inv),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        &audio,
        None,
        "now",
    );
    assert!(
        markdown.contains("MIC 1 — 3s clip (1 in take)"),
        "{markdown}"
    );
    assert!(
        markdown.contains(
            "- MIC 1 clips 3 s in total; 1 s inside a take: S1 00:01:40 (Template) — other takes exist, so no re-record is needed."
        ),
        "{markdown}"
    );
}

#[test]
fn the_audio_summary_follows_inventory_order_and_ignores_unknown_shoots() {
    let inv = inventory(serde_json::json!({
        "shoots": [
            {"shoot": "b", "cameras": [], "mics": [{"number": 1}], "sync": {"aligned": true}},
            {"shoot": "a", "cameras": [], "mics": [{"number": 1}], "sync": {"aligned": true}}
        ]
    }));
    let block = |seconds: &[f64], title: &str| {
        let events = crate::audio::group_clip_events(seconds, 2.0);
        let takes = [crate::audio::AudioTake {
            item: None,
            title: Some(title.into()),
            start: seconds[0] - 5.0,
            end: seconds[0] + 10.0,
        }];
        let in_takes = crate::audio::clip_events_in_takes(&events, &takes, 1.0);
        crate::audio::coverage_audio(&events, &in_takes)
    };
    let audio = std::collections::BTreeMap::from([
        ("b".to_string(), block(&[100.0], "First")),
        ("a".to_string(), block(&[200.0], "Second")),
        (
            "ghost".to_string(),
            block(&[300.0, 301.0, 302.0, 303.0], "Ghost"),
        ),
    ]);
    let markdown = render_materials_doc(
        Some(&inv),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        &audio,
        None,
        "now",
    );
    assert!(
        markdown.contains(
            "- MIC 1 clips 2 s in total; 2 s inside a take: S1 00:01:40 (First), S2 00:03:20 (Second) — other takes exist, so no re-record is needed."
        ),
        "{markdown}"
    );
    assert!(!markdown.contains("Ghost"), "{markdown}");
}

#[test]
fn delivery_names_the_shoot_with_the_timecode() {
    let mut item = item("covered", vec![verdict("scissors", StepStatus::Shown)]);
    item.delivery = Some(Delivery {
        needs_rerecord: true,
        flubs: vec![crate::classify::Flub {
            shoot: Some("s1".into()),
            start: Some(5.0),
            end: Some(6.0),
            quote: Some("oops".into()),
            note: None,
        }],
        ..Delivery::default()
    });
    let coverage = std::collections::BTreeMap::from([("cut".into(), item)]);
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "duration": "100/1", "liveness": "live"}],
            "mics": [],
            "sync": {"aligned": true}
        }]
    }));
    let markdown = render_materials_doc(
        Some(&inv),
        &coverage,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(markdown.contains("- S1 00:00:05 “oops”"), "{markdown}");
}

#[test]
fn shoot_timeline_uses_the_best_hit() {
    let mut item = item("covered", vec![verdict("scissors", StepStatus::Shown)]);
    item.hits = vec![
        crate::excerpts::Hit {
            shoot: "s1".into(),
            start: 10.0,
            quote: Some("mention".into()),
            kind: Some("mention".into()),
            confidence: Some(0.9),
            ..crate::excerpts::Hit::default()
        },
        crate::excerpts::Hit {
            shoot: "s1".into(),
            start: 20.0,
            quote: Some("demo".into()),
            kind: Some("demo".into()),
            confidence: Some(0.6),
            ..crate::excerpts::Hit::default()
        },
    ];
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "duration": "100/1", "liveness": "live"}],
            "mics": [],
            "sync": {"aligned": true}
        }]
    }));
    let coverage = std::collections::BTreeMap::from([("cut".into(), item)]);
    let markdown = render_materials_doc(
        Some(&inv),
        &coverage,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(markdown.contains("Cutting felt 00:00:20"), "{markdown}");
}

#[test]
fn a_stale_warning_names_an_existing_command() {
    let mut item = item("covered", vec![verdict("scissors", StepStatus::Shown)]);
    item.visual_stale = true;
    let coverage = std::collections::BTreeMap::from([("cut".into(), item)]);
    let markdown = render_materials_doc(
        None,
        &coverage,
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(markdown.contains("course verify-plan"), "{markdown}");
}

#[test]
fn an_empty_inventory_does_not_print_negative_hours() {
    let inv = inventory(serde_json::json!({"shoots": []}));
    let markdown = render_materials_doc(
        Some(&inv),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(!markdown.contains("-0.00"), "{markdown}");
    assert!(!markdown.contains("Short names: ."), "{markdown}");
    assert!(
        markdown.contains("## What Each Shoot Holds\n\n- none."),
        "{markdown}"
    );
}

#[test]
fn the_source_table_escapes_pipes() {
    let inv = inventory(serde_json::json!({
        "shoots": [{
            "shoot": "s1",
            "cameras": [{"number": 1, "duration": "100/1", "liveness": "live"}],
            "mics": [],
            "sync": {"aligned": false, "note": "x | y"}
        }]
    }));
    let markdown = render_materials_doc(
        Some(&inv),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        &std::collections::BTreeMap::new(),
        None,
        "now",
    );
    assert!(markdown.contains("x \\| y"), "{markdown}");
}
