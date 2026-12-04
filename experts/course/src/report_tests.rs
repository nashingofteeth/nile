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
